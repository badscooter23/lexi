//! Keeping and deleting sessions (`docs/session-design.md` §7): the last
//! `sessions_keep` unpinned sessions are kept, pinned ones never removed,
//! `session rm` deletes several or the ones older than a date, and `session
//! list` shows each one's size. No provider is called: starting a session
//! sends nothing.

mod common;

use common::{lexi_out, seeded_home, stderr, stdout};
use serde_json::Value;
use std::path::Path;

fn ok(home: &Path, args: &[&str]) -> Value {
    let mut a = vec!["--json"];
    a.extend_from_slice(args);
    let o = lexi_out(home, &a);
    assert!(o.status.success(), "{args:?}: {}", stderr(&o));
    serde_json::from_str(stdout(&o).trim()).unwrap()
}

fn new_session(home: &Path, title: &str) -> String {
    let s = ok(
        home,
        &["session", "new", "--with", "anthropic", "--title", title],
    );
    s["id"].as_str().unwrap().to_string()
}

fn listed(home: &Path) -> Vec<Value> {
    ok(home, &["session", "list"]).as_array().unwrap().clone()
}

fn ids(list: &[Value]) -> Vec<String> {
    list.iter()
        .map(|s| s["id"].as_str().unwrap().to_string())
        .collect()
}

/// Rewrite a session's `updated` time (as if last used then).
fn set_updated(home: &Path, id: &str, when: &str) {
    let p = home.join("sessions").join(id).join("session.json");
    let mut s: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    s["updated"] = Value::from(when);
    std::fs::write(&p, serde_json::to_string_pretty(&s).unwrap()).unwrap();
}

#[test]
fn sessions_started_in_the_same_second_list_newest_first() {
    let home = seeded_home();
    let h = home.path();
    let made: Vec<String> = (1..=5).map(|n| new_session(h, &format!("s{n}"))).collect();
    let mut want = made.clone();
    want.reverse();
    assert_eq!(ids(&listed(h)), want);
    // The latest is the last one started.
    let s = ok(h, &["session", "show"]);
    assert_eq!(s["id"], made[4].as_str());
}

#[test]
fn the_last_n_unpinned_sessions_are_kept() {
    let home = seeded_home();
    let h = home.path();
    let o = lexi_out(h, &["config", "set", "sessions_keep", "many"]);
    assert!(!o.status.success());
    assert!(stderr(&o).contains("sessions_keep"), "{}", stderr(&o));
    ok(h, &["config", "set", "sessions_keep", "2"]);

    let s1 = new_session(h, "one");
    let s2 = new_session(h, "two");
    // Pinning keeps s1, and doesn't count it or move it up the list.
    let before = ok(h, &["session", "show", &s1])["updated"].clone();
    let p = ok(h, &["session", "pin", &s1]);
    assert_eq!(p["pinned"], true);
    assert_eq!(p["updated"], before);
    let s3 = new_session(h, "three");
    assert_eq!(ids(&listed(h)).len(), 3);

    // A fourth: s2, the oldest unpinned one, goes.
    let o = lexi_out(
        h,
        &["session", "new", "--with", "anthropic", "--title", "four"],
    );
    assert!(o.status.success(), "{}", stderr(&o));
    let err = stderr(&o);
    assert!(err.contains("removed 1 old session"), "{err}");
    assert!(err.contains(&s2), "{err}");
    let now = ids(&listed(h));
    assert_eq!(now.len(), 3, "{now:?}");
    assert!(!now.contains(&s2));
    assert!(now.contains(&s1) && now.contains(&s3));
    assert!(!h.join("sessions").join(&s2).exists());

    // In --json, the new session lists what it removed.
    let s5 = ok(
        h,
        &["session", "new", "--with", "anthropic", "--title", "five"],
    );
    assert_eq!(s5["removed_sessions"], serde_json::json!([s3]));
    // ... but that isn't saved in the session.
    let id5 = s5["id"].as_str().unwrap();
    assert!(ok(h, &["session", "show", id5])["removed_sessions"].is_null());

    // Unpinned, s1 is just one more.
    ok(h, &["session", "unpin", &s1]);
    let l = listed(h);
    assert!(l.iter().all(|s| s["pinned"] == false), "{l:?}");

    // 0 keeps them all.
    ok(h, &["config", "set", "sessions_keep", "0"]);
    for n in 0..3 {
        new_session(h, &format!("more {n}"));
    }
    assert_eq!(listed(h).len(), 6);
}

#[test]
fn rm_deletes_several_or_the_old_ones_and_list_shows_sizes() {
    let home = seeded_home();
    let h = home.path();
    let old = new_session(h, "old");
    let old_pinned = new_session(h, "old but pinned");
    let recent = new_session(h, "recent");
    ok(h, &["session", "pin", &old_pinned]);
    // A file of a reply's, then `updated` set back (rewriting session.json,
    // as saving a reply's file does).
    let files = h.join("sessions").join(&old).join("files");
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(files.join("a.png"), vec![0u8; 5000]).unwrap();
    set_updated(h, &old, "2026-01-02T03:04:05Z");
    set_updated(h, &old_pinned, "2026-01-02T03:04:05Z");

    // Sizes: the session's file and its files; the index notices the edit.
    let l = listed(h);
    let of = |id: &str| l.iter().find(|s| s["id"] == id).unwrap().clone();
    assert!(of(&old)["size"].as_u64().unwrap() > 5000, "{l:?}");
    assert!(of(&recent)["size"].as_u64().unwrap() < 5000);
    assert_eq!(of(&old)["updated"], "2026-01-02T03:04:05Z");
    assert_eq!(ids(&l)[0], recent, "{l:?}");
    assert!(h.join("sessions/index.json").is_file());
    let o = lexi_out(h, &["session", "list", "--sort", "size"]);
    let out = stdout(&o);
    assert!(out.contains("Size"), "{out}");
    assert!(out.contains("2 of 100 sessions (2%, +1 pinned)"), "{out}");
    assert!(out.contains(" of 1.0 GB (<0.01%)."), "{out}");
    assert!(!out.contains("Near the limit"), "{out}");
    assert!(
        out.find("old\u{20}").unwrap_or(0) < out.find("recent").unwrap(),
        "{out}"
    );

    // Older than: a dry run first, the pinned one kept.
    let bad = lexi_out(h, &["session", "rm", "--older-than", "last week"]);
    assert!(!bad.status.success());
    let r = ok(
        h,
        &["session", "rm", "--older-than", "2026-06-01", "--dry-run"],
    );
    assert_eq!(r["removed"], serde_json::json!([old]));
    assert_eq!(r["kept_pinned"], serde_json::json!([old_pinned]));
    assert!(r["freed"].as_u64().unwrap() > 5000);
    assert_eq!(listed(h).len(), 3);
    let o = lexi_out(h, &["session", "rm", "--older-than", "30d"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(stdout(&o).contains("Deleted 1 session"), "{}", stdout(&o));
    assert!(stdout(&o).contains("Kept 1 pinned"), "{}", stdout(&o));
    assert_eq!(ids(&listed(h)), vec![recent.clone(), old_pinned.clone()]);

    // Named ones go, pinned or not; an unknown one stops it all.
    let o = lexi_out(h, &["session", "rm", &recent, "20260101-000000-0000"]);
    assert!(!o.status.success());
    assert_eq!(listed(h).len(), 2);
    let r = ok(h, &["session", "rm", &recent, &old_pinned]);
    assert_eq!(r["removed"].as_array().unwrap().len(), 2);
    assert!(listed(h).is_empty());
}

#[test]
fn the_space_limit_and_the_thresholds() {
    let home = seeded_home();
    let h = home.path();
    for (k, bad) in [
        ("sessions_max_size", "lots"),
        ("sessions_keep_threshold", "0"),
        ("sessions_size_threshold", "120%"),
    ] {
        let o = lexi_out(h, &["config", "set", k, bad]);
        assert!(!o.status.success(), "{k} {bad}");
        assert!(stderr(&o).contains(k), "{}", stderr(&o));
    }
    let big = new_session(h, "big");
    let small = new_session(h, "small");
    // `big` gets a 6 KB file, and is the older of the two.
    let files = h.join("sessions").join(&big).join("files");
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(files.join("a.png"), vec![0u8; 6000]).unwrap();
    set_updated(h, &big, "2026-01-02T03:04:05Z");

    // Just over what the two use now (a new session is bigger than the
    // margin), and past 50% of it: near the space limit.
    let sp = listed(h);
    assert_eq!(sp.len(), 2);
    let used: u64 = sp.iter().map(|s| s["size"].as_u64().unwrap()).sum();
    let small_size = sp.iter().find(|s| s["id"] == small.as_str()).unwrap()["size"]
        .as_u64()
        .unwrap();
    let limit = (used + small_size / 2).to_string();
    ok(h, &["config", "set", "sessions_max_size", &limit]);
    ok(h, &["config", "set", "sessions_size_threshold", "50%"]);
    let out = stdout(&lexi_out(h, &["session", "list"]));
    assert!(out.contains("Near the limit (space)"), "{out}");
    assert!(out.contains("2 of 100 sessions"), "{out}");

    // A third session goes over it: the oldest unpinned one, `big`, goes.
    let o = lexi_out(h, &["--json", "session", "new", "--with", "anthropic"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let s: Value = serde_json::from_str(stdout(&o).trim()).unwrap();
    assert_eq!(s["removed_sessions"], serde_json::json!([big]));
    assert!(stderr(&o).contains("KB in all"), "{}", stderr(&o));
    let now = ids(&listed(h));
    assert!(now.contains(&small) && !now.contains(&big), "{now:?}");

    // Near the session limit too: 2 of 3 is past 50%.
    ok(h, &["config", "set", "sessions_keep", "3"]);
    ok(h, &["config", "set", "sessions_keep_threshold", "50"]);
    let out = stdout(&lexi_out(h, &["session", "list"]));
    assert!(out.contains("2 of 3 sessions"), "{out}");
    assert!(out.contains("Near the limit (sessions"), "{out}");
    // 0: no limits.
    ok(h, &["config", "set", "sessions_keep", "0"]);
    ok(h, &["config", "set", "sessions_max_size", "0"]);
    let out = stdout(&lexi_out(h, &["session", "list"]));
    assert!(out.contains("2 sessions, no limit"), "{out}");
    assert!(!out.contains("Near"), "{out}");
}

#[test]
fn session_limits_shows_and_changes_the_limits() {
    let home = seeded_home();
    let h = home.path();
    new_session(h, "one");
    let sp = ok(h, &["session", "limits"]);
    assert_eq!(sp["keep"], 100);
    assert_eq!(sp["max_size"], 1_000_000_000u64);
    assert_eq!(sp["keep_threshold"], 80);
    assert_eq!(sp["unpinned"], 1);
    assert_eq!(sp["keep_percent"], 1.0);
    assert!(sp["size_percent"].as_f64().unwrap() < 0.01, "{sp}");
    let out = stdout(&lexi_out(h, &["session", "limits"]));
    assert!(
        out.contains("Session limits") && out.contains("1.0 GB") && out.contains("80%"),
        "{out}"
    );

    let sp = ok(
        h,
        &[
            "session",
            "limits",
            "--keep",
            "2",
            "--max-size",
            "2GB",
            "--keep-threshold",
            "50",
        ],
    );
    assert_eq!(sp["keep"], 2);
    assert_eq!(sp["max_size"], 2_000_000_000u64);
    assert_eq!(sp["near_keep"], true);
    // Saved in config.json, where `config` sees them too.
    let cfg = ok(h, &["config", "list"]);
    assert_eq!(cfg["sessions_keep"], 2);
    assert_eq!(cfg["sessions_max_size"], "2GB");
    assert!(stdout(&lexi_out(h, &["session", "list"])).contains("1 of 2 sessions (50%)"));
    assert_eq!(sp["keep_percent"], 50.0);

    // A bad value changes nothing.
    let o = lexi_out(
        h,
        &["session", "limits", "--keep", "5", "--size-threshold", "0"],
    );
    assert!(!o.status.success());
    assert!(
        stderr(&o).contains("sessions_size_threshold"),
        "{}",
        stderr(&o)
    );
    assert_eq!(ok(h, &["session", "limits"])["keep"], 2);
}
