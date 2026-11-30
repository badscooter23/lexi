//! Chat sessions (`docs/session-design.md`): saved, multi-model
//! conversations. A session has participants (a provider and key, a model,
//! and that API's own settings) and turns; each turn goes to every
//! participant at once, and each reply keeps its stats. Every participant
//! sees one shared thread: for each earlier turn, the **carried reply** —
//! the one you chose, else the synthesis, else the judge's pick, else the
//! participant's own reply (§3.1). A judge model can rank a turn's replies
//! and a synthesizer write one answer from them (§4, §5), on request or
//! after every turn. Tools (web search) are the API definitions' tool
//! presets, chosen for the whole session with a per-participant override
//! (§3.7). A reply can be images (an image model, or a chat model's image
//! tool); a carried image goes on to the models that take images (§3.3).
//! Near a model's context window, a session can be compressed (a summary
//! sent instead of its oldest turns), pruned, or continued in a new session
//! from a summary (§3.6). A participant can be a coding **agent** (Claude
//! Code; `docs/agent-design.md`): it works in the session's workspace
//! folder, gets only each new message (it keeps its own conversation, which
//! the next turn resumes) and reports its steps. With `write` access each
//! agent works in a git worktree of its own under the session's folder; its
//! changes are committed there each turn and saved as a diff, and
//! [`apply_changes`] puts them into your workspace.
//!
//! Stored as `sessions/<id>/session.json` in the Lexi home; files a reply
//! produces (images) go beside it. API keys are never stored, only a key's
//! name. `sessions/index.json` caches each session's summary and size on
//! disk. Starting a session keeps the last `sessions_keep` (config.json,
//! default 100; 0 keeps all) unpinned ones, and all of them under
//! `sessions_max_size` (default 1 GB); pinned sessions are never removed
//! that way (§7).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

use crate::{config, HostError};

/// The version of the session file Lexi writes.
pub const SESSION_VERSION: u64 = 1;

fn sessions_dir() -> PathBuf {
    config::lexi_home().join("sessions")
}

fn session_dir(id: &str) -> Result<PathBuf, HostError> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(HostError::Invalid(format!("invalid session id {id:?}")));
    }
    Ok(sessions_dir().join(id))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `secs` since the epoch as `YYYY-MM-DDTHH:MM:SSZ`.
pub(crate) fn utc_iso(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Now as `YYYY-MM-DDTHH:MM:SS.mmmZ`: to the millisecond, so sessions used
/// in the same second still sort by when (older files have whole seconds,
/// which sort the same way except within that second).
fn now_iso() -> String {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = utc_iso(t.as_secs());
    format!("{}.{:03}Z", secs.trim_end_matches('Z'), t.subsec_millis())
}

/// A new session id: the UTC time, and a short suffix so two made in the
/// same second differ (`20261128-153012-4f2a`).
fn new_id() -> String {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let iso = utc_iso(t.as_secs());
    let stamp: String = iso
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == 'T')
        .collect::<String>()
        .replace('T', "-");
    format!("{stamp}-{:04x}", (t.subsec_nanos() >> 8) & 0xffff)
}

/// A participant from `PROVIDER[#KEY][:MODEL]` (the CLI's `--with`).
pub fn parse_participant(spec: &str) -> Result<Value, HostError> {
    let (who, model) = match spec.split_once(':') {
        Some((w, m)) if !m.is_empty() => (w, Some(m)),
        _ => (spec, None),
    };
    let (provider, key) = config::split_key_arg(who, None)?;
    if provider.is_empty() {
        return Err(HostError::Invalid(format!(
            "a participant is PROVIDER[#KEY][:MODEL], not {spec:?}"
        )));
    }
    Ok(json!({ "provider": provider, "key": key, "model": model }))
}

/// How a participant is named: `openai#work · gpt-4o`.
fn participant_label(p: &Value) -> String {
    let mut s = p["provider"].as_str().unwrap_or("").to_string();
    if let Some(k) = p["key"].as_str() {
        s.push_str(&config::key_label(k));
    }
    if let Some(m) = p["model"].as_str() {
        s.push_str(" · ");
        s.push_str(m);
    }
    s
}

/// Fill in a participant's `id` (`p1`, `p2`, … unused in `taken`), `label`
/// and `settings`, and check its provider exists.
fn complete_participant(mut p: Value, taken: &[String]) -> Result<Value, HostError> {
    let provider = p["provider"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| HostError::Invalid("a participant needs a provider".into()))?
        .to_string();
    // A shipped agent (`claude-code`) named for the first time gets its
    // provider entry.
    crate::agent::ensure_agent_provider(&provider)?;
    let providers = config::load_providers()?;
    if providers
        .pointer(&format!("/providers/{provider}"))
        .is_none()
    {
        return Err(HostError::UnknownProvider(provider));
    }
    if crate::agent::agent_api(&provider).is_some() {
        p["kind"] = Value::from("agent");
    } else if let Some(o) = p.as_object_mut() {
        o.remove("kind");
    }
    if p.get("id").and_then(Value::as_str).is_none() {
        let id = (1..)
            .map(|n| format!("p{n}"))
            .find(|id| !taken.contains(id))
            .unwrap();
        p["id"] = Value::from(id);
    }
    if !p.get("settings").is_some_and(Value::is_object) {
        p["settings"] = json!({});
    }
    p["label"] = Value::from(participant_label(&p));
    Ok(p)
}

fn read_session(id: &str) -> Result<Value, HostError> {
    let path = session_dir(id)?.join("session.json");
    let text = std::fs::read_to_string(&path)
        .map_err(|_| HostError::Invalid(format!("no session {id:?}")))?;
    Ok(serde_json::from_str(&text)?)
}

fn write_session(s: &Value) -> Result<(), HostError> {
    let id = s["id"].as_str().unwrap_or_default();
    let dir = session_dir(id)?;
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join("session.json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(s)?)?;
    std::fs::rename(&tmp, dir.join("session.json"))?;
    Ok(())
}

/// Start a session: `spec` is `{title?, system?, participants: [{provider,
/// key?, model?, settings?}…]}` (at least one). Returns the session; past
/// `sessions_keep` or `sessions_max_size`, the least recently used unpinned
/// sessions are removed and listed in its `removed_sessions` (not saved).
pub fn new_session(spec: &Value) -> Result<Value, HostError> {
    let s = create_session(spec)?;
    Ok(with_retention(s))
}

/// Remove what [`apply_limits`] says, and note it on `s` (the new session,
/// which is never removed).
fn with_retention(mut s: Value) -> Value {
    let id = s["id"].as_str().unwrap_or_default().to_string();
    let removed = apply_limits(&id);
    if !removed.is_empty() {
        s["removed_sessions"] = json!(removed);
    }
    s
}

fn create_session(spec: &Value) -> Result<Value, HostError> {
    let list = spec
        .get("participants")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .ok_or_else(|| {
            HostError::Invalid(
                "a session needs at least one participant (PROVIDER[#KEY][:MODEL])".into(),
            )
        })?;
    let mut participants: Vec<Value> = Vec::new();
    for p in list {
        let taken: Vec<String> = participants
            .iter()
            .filter_map(|x| x["id"].as_str().map(String::from))
            .collect();
        participants.push(complete_participant(p.clone(), &taken)?);
    }
    let now = now_iso();
    let mut s = json!({
        "version": SESSION_VERSION,
        "id": new_id(),
        "title": spec.get("title").and_then(Value::as_str).unwrap_or(""),
        "created": now,
        "updated": now,
        "system": spec.get("system").cloned().unwrap_or(Value::Null),
        "participants": participants,
        "judge": null,
        "synthesizer": null,
        "auto_judge": false,
        "auto_synthesize": false,
        "keep": "all",
        "tools": [],
        "turns": [],
    });
    apply_review_settings(&mut s, spec)?;
    write_session(&s)?;
    Ok(s)
}

/// `judge`, `synthesizer` (a participant spec, or null), `auto_judge`,
/// `auto_synthesize` (booleans) and `keep` (`all` | `carried`) from `patch`.
fn apply_review_settings(s: &mut Value, patch: &Value) -> Result<(), HostError> {
    for (k, id) in [("judge", "judge"), ("synthesizer", "synthesizer")] {
        match patch.get(k) {
            None => {}
            Some(Value::Null) => s[k] = Value::Null,
            Some(p) => {
                let mut p = p.clone();
                p["id"] = Value::from(id);
                p["settings"] = p.get("settings").cloned().unwrap_or_else(|| json!({}));
                let p = complete_participant(p, &[])?;
                if is_agent(&p) {
                    return Err(HostError::Invalid(format!(
                        "an agent can't be the {k} yet: pick a model"
                    )));
                }
                s[k] = p;
            }
        }
    }
    for k in ["auto_judge", "auto_synthesize"] {
        if let Some(v) = patch.get(k) {
            s[k] = Value::Bool(
                v.as_bool()
                    .ok_or_else(|| HostError::Invalid(format!("{k} is true or false")))?,
            );
        }
    }
    if let Some(v) = patch.get("tools") {
        s["tools"] = Value::Array(tool_list(v)?);
    }
    if let Some(v) = patch.get("workspace") {
        // `{access}` alone changes the access of the folder already set.
        let mut v = v.clone();
        if v.is_object() && v.get("path").is_none() {
            match s["workspace"]["path"].as_str() {
                Some(cur) => v["path"] = Value::from(cur),
                None => {
                    return Err(HostError::Invalid(
                        "this session has no workspace folder yet: give one".into(),
                    ))
                }
            }
        }
        let mut new = workspace_of(&v)?;
        let old = s["workspace"].clone();
        if old.is_object() && old["path"] != new["path"] {
            // The agents' worktrees are of the old folder's repository.
            remove_worktrees(s, None);
        } else if let (Some(b), true) = (old.get("base"), new.is_object()) {
            new["base"] = b.clone();
        }
        s["workspace"] = new;
    }
    if let Some(v) = patch.get("keep") {
        match v.as_str() {
            Some("all") | Some("carried") => s["keep"] = v.clone(),
            _ => {
                return Err(HostError::Invalid(
                    "keep is \"all\" (every reply) or \"carried\" (only the carried reply, once judged or synthesized)".into(),
                ))
            }
        }
    }
    Ok(())
}

/// Whether a participant is a coding agent (`docs/agent-design.md`).
pub(crate) fn is_agent(p: &Value) -> bool {
    p["kind"] == "agent"
}

/// The workspace agents work in (`docs/agent-design.md` §4), from a path or
/// `{path, access?}`: `{path, access}`, the path absolute and a folder;
/// `access` is `read` (they look, and run read-only commands, in the folder
/// itself) or `write` (each changes a git worktree of its own; the folder
/// must be in a git repository with a commit). Null removes it.
fn workspace_of(v: &Value) -> Result<Value, HostError> {
    let (path, access) = match v {
        Value::Null => return Ok(Value::Null),
        Value::String(p) => (p.clone(), "read".to_string()),
        Value::Object(o) => (
            o.get("path")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            o.get("access")
                .and_then(Value::as_str)
                .unwrap_or("read")
                .to_string(),
        ),
        _ => {
            return Err(HostError::Invalid(
                "a workspace is a folder's path (or {path, access})".into(),
            ))
        }
    };
    if path.trim().is_empty() {
        return Err(HostError::Invalid("a workspace needs a folder".into()));
    }
    let path = path.trim();
    let expanded = match path.strip_prefix("~/").or(path.strip_prefix("~\\")) {
        Some(rest) => dirs::home_dir().unwrap_or_default().join(rest),
        None if path == "~" => dirs::home_dir().unwrap_or_default(),
        None => std::path::PathBuf::from(path),
    };
    let dir = std::fs::canonicalize(&expanded)
        .map_err(|e| HostError::Invalid(format!("no folder {path:?}: {e}")))?;
    if !dir.is_dir() {
        return Err(HostError::Invalid(format!("{path:?} isn't a folder")));
    }
    match access.as_str() {
        "read" => {}
        "write" => {
            crate::git::repo_of(&dir).map_err(HostError::Invalid)?;
        }
        other => {
            return Err(HostError::Invalid(format!(
                "access is read (agents look) or write (each changes its own copy), not {other:?}"
            )))
        }
    }
    let mut text = dir.to_string_lossy().to_string();
    // Windows' canonical form starts `\\?\`; agents want the plain path.
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        text = rest.to_string();
    }
    Ok(json!({ "path": text, "access": access }))
}

/// A list of tool preset names (`["web_search"]`; null or `[]` none).
fn tool_list(v: &Value) -> Result<Vec<Value>, HostError> {
    match v {
        Value::Null => Ok(Vec::new()),
        Value::Array(a) if a.iter().all(|x| x.as_str().is_some_and(|n| !n.is_empty())) => {
            let mut out: Vec<Value> = Vec::new();
            for x in a {
                if !out.contains(x) {
                    out.push(x.clone());
                }
            }
            Ok(out)
        }
        _ => Err(HostError::Invalid(
            "tools is a list of tool preset names (like [\"web_search\"])".into(),
        )),
    }
}

/// The tools a participant asks for: its own `tools` (an override, `[]`
/// none) when it has one, else the session's.
fn wanted_tools(s: &Value, p: &Value) -> Vec<String> {
    let list = if p["tools"].is_array() {
        &p["tools"]
    } else {
        &s["tools"]
    };
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(String::from))
        .collect()
}

/// One session, as saved.
pub fn get_session(id: &str) -> Result<Value, HostError> {
    read_session(id)
}

/// A session's summary: `{id, title, created, updated, turns, participants:
/// [label…], pinned, size}` (`size`: bytes on disk, its files included).
fn summary(s: &Value, size: u64) -> Value {
    json!({
        "id": s["id"],
        "title": s["title"],
        "created": s["created"],
        "updated": s["updated"],
        "turns": s["turns"].as_array().map_or(0, Vec::len),
        "participants": s["participants"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| p["label"].clone())
            .collect::<Vec<_>>(),
        "pinned": s["pinned"].as_bool().unwrap_or(false),
        "size": size,
    })
}

/// The bytes of every file under `dir`.
fn dir_size(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    rd.flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(_) => e.metadata().map_or(0, |m| m.len()),
            Err(_) => 0,
        })
        .sum()
}

/// A file's modification time in nanoseconds (0 when unknown).
fn mtime_ns(m: &std::fs::Metadata) -> u64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64)
}

/// The version of `sessions/index.json`.
const INDEX_VERSION: u64 = 1;

/// Every session's summary, from `sessions/index.json` where its file
/// hasn't changed since (same modification time and length), else read
/// again; the index is rewritten when anything changed. Unordered.
fn indexed_sessions() -> Result<Vec<Value>, HostError> {
    let dir = sessions_dir();
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let index_path = dir.join("index.json");
    let old: Map<String, Value> = std::fs::read_to_string(&index_path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(|v| v["version"] == INDEX_VERSION)
        .and_then(|mut v| v.get_mut("sessions").map(Value::take))
        .and_then(|v| match v {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default();
    let mut fresh = Map::new();
    let mut changed = false;
    let mut out = Vec::new();
    for ent in std::fs::read_dir(&dir)? {
        let ent = ent?;
        if !ent.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let id = ent.file_name().to_string_lossy().to_string();
        let Ok(meta) = std::fs::metadata(ent.path().join("session.json")) else {
            continue;
        };
        let (mtime, len) = (mtime_ns(&meta), meta.len());
        let entry = match old.get(&id) {
            Some(e) if e["mtime"] == mtime && e["len"] == len && e["summary"].is_object() => {
                e.clone()
            }
            _ => {
                let Ok(s) = read_session(&id) else {
                    continue;
                };
                changed = true;
                json!({ "mtime": mtime, "len": len, "summary": summary(&s, dir_size(&ent.path())) })
            }
        };
        out.push(entry["summary"].clone());
        fresh.insert(id, entry);
    }
    if changed || fresh.len() != old.len() {
        // Only a cache: another Lexi writing it at the same time is harmless.
        let tmp = dir.join(format!("index.json.{}.tmp", std::process::id()));
        let body = json!({ "version": INDEX_VERSION, "sessions": fresh });
        if std::fs::write(&tmp, body.to_string()).is_ok() {
            let _ = std::fs::rename(&tmp, &index_path);
        }
    }
    Ok(out)
}

/// Every session's summary (`{id, title, created, updated, turns,
/// participants, pinned, size}`), the most recently used first.
pub fn list_sessions() -> Result<Vec<Value>, HostError> {
    let mut all = indexed_sessions()?;
    all.sort_by(|a, b| {
        b["updated"]
            .as_str()
            .cmp(&a["updated"].as_str())
            .then(b["id"].as_str().cmp(&a["id"].as_str()))
    });
    Ok(all)
}

/// `sessions_keep` when config.json doesn't set it.
pub const DEFAULT_SESSIONS_KEEP: u64 = 100;

/// How much of an agent's changes (its diff) the judge and synthesizer read
/// (`agent_diff_chars` in config.json; 0 = none).
pub const DEFAULT_AGENT_DIFF_CHARS: u64 = 20_000;

/// How many coding agents a turn runs at once (`agents_parallel` in
/// config.json): the rest wait (agent-design §14.5).
pub const DEFAULT_AGENTS_PARALLEL: u64 = 2;

fn agents_parallel() -> usize {
    config::load_config()
        .ok()
        .and_then(|c| c.get("agents_parallel").and_then(config::whole_number))
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT_AGENTS_PARALLEL) as usize
}
/// `sessions_max_size` when config.json doesn't set it: 1 GB.
pub const DEFAULT_SESSIONS_MAX_SIZE: &str = "1 GB";
/// `sessions_keep_threshold` / `sessions_size_threshold` when not set: the
/// share of a limit (percent) at which the session list offers its tools.
pub const DEFAULT_SESSIONS_THRESHOLD: u64 = 80;

/// A size in bytes from `1500`, `500 MB`, `2GB`, `1.5 TB` (KB, MB, GB, TB
/// are powers of 1000; `K`/`M`/`G`/`T` too).
pub(crate) fn parse_size(v: &Value) -> Option<u64> {
    if let Some(n) = v.as_u64() {
        return Some(n);
    }
    let t = v.as_str()?.trim().to_ascii_uppercase();
    let split = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(t.len());
    let (num, unit) = t.split_at(split);
    let n: f64 = num.parse().ok()?;
    let mult = match unit.trim().trim_end_matches('B') {
        "" => 1.0,
        "K" => 1e3,
        "M" => 1e6,
        "G" => 1e9,
        "T" => 1e12,
        _ => return None,
    };
    (n >= 0.0 && n.is_finite()).then(|| (n * mult).round() as u64)
}

/// A percent from `80` or `"80%"`: 1 to 100.
pub(crate) fn parse_percent(v: &Value) -> Option<u64> {
    let n = v.as_u64().or_else(|| {
        v.as_str()
            .and_then(|s| s.trim().trim_end_matches('%').trim().parse().ok())
    })?;
    (1..=100).contains(&n).then_some(n)
}

/// The session limits from config.json: `(keep, max_size, keep_threshold,
/// size_threshold)` (0 = no limit).
fn session_limits() -> (u64, u64, u64, u64) {
    let c = config::load_config().unwrap_or(Value::Null);
    let keep = c
        .get("sessions_keep")
        .and_then(config::whole_number)
        .unwrap_or(DEFAULT_SESSIONS_KEEP);
    let max = c
        .get("sessions_max_size")
        .and_then(parse_size)
        .or_else(|| parse_size(&Value::from(DEFAULT_SESSIONS_MAX_SIZE)))
        .unwrap_or(0);
    let pct = |k: &str| {
        c.get(k)
            .and_then(parse_percent)
            .unwrap_or(DEFAULT_SESSIONS_THRESHOLD)
    };
    (
        keep,
        max,
        pct("sessions_keep_threshold"),
        pct("sessions_size_threshold"),
    )
}

/// How full the session store is, from the list's summaries: `{count,
/// pinned, unpinned, size, keep, max_size, keep_percent, size_percent,
/// keep_threshold, size_threshold, near_keep, near_size, near}`
/// (`*_percent`: how much of the limit is used, null without one). `keep` limits the unpinned sessions,
/// `max_size` all of them (bytes); a limit of 0 is none. `near_*` is past
/// its threshold (a percent of the limit).
fn space_of(all: &[Value]) -> Value {
    let (keep, max, kt, st) = session_limits();
    let pinned = all.iter().filter(|s| s["pinned"] == true).count() as u64;
    let unpinned = all.len() as u64 - pinned;
    let size: u64 = all.iter().filter_map(|s| s["size"].as_u64()).sum();
    let near_keep = keep > 0 && unpinned * 100 >= keep * kt;
    let near_size = max > 0 && (size as u128) * 100 >= (max as u128) * st as u128;
    let percent = |used: u64, limit: u64| (limit > 0).then(|| used as f64 * 100.0 / limit as f64);
    json!({
        "count": all.len(),
        "pinned": pinned,
        "unpinned": unpinned,
        "size": size,
        "keep": keep,
        "max_size": max,
        "keep_percent": percent(unpinned, keep),
        "size_percent": percent(size, max),
        "keep_threshold": kt,
        "size_threshold": st,
        "near_keep": near_keep,
        "near_size": near_size,
        "near": near_keep || near_size,
    })
}

/// How full the session store is against its limits (`sessions_keep`,
/// `sessions_max_size`) and their thresholds; see the fields in the list's
/// status line (`session list`, the Chat tab).
pub fn sessions_space() -> Result<Value, HostError> {
    Ok(space_of(&list_sessions()?))
}

/// The session limits' config.json keys, by the names `set_session_limits`
/// takes.
const LIMIT_KEYS: [(&str, &str); 4] = [
    ("keep", "sessions_keep"),
    ("max_size", "sessions_max_size"),
    ("keep_threshold", "sessions_keep_threshold"),
    ("size_threshold", "sessions_size_threshold"),
];

/// Change the session limits: `patch` is `{keep?, max_size?,
/// keep_threshold?, size_threshold?}` (how many unpinned sessions to keep,
/// 0 = all; all sessions' disk space, `2 GB` or bytes, 0 = no limit; the
/// percent of each limit at which the session list offers its tools).
/// Saved in config.json (`sessions_keep`, `sessions_max_size`,
/// `sessions_keep_threshold`, `sessions_size_threshold`); nothing is
/// removed until the next session starts. Returns [`sessions_space`].
pub fn set_session_limits(patch: &Value) -> Result<Value, HostError> {
    let o = patch
        .as_object()
        .ok_or_else(|| HostError::Invalid("the limits are an object".into()))?;
    if let Some(k) = o.keys().find(|k| !LIMIT_KEYS.iter().any(|(n, _)| n == k)) {
        return Err(HostError::Invalid(format!(
            "no session limit {k:?} (keep, max_size, keep_threshold, size_threshold)"
        )));
    }
    let updates: serde_json::Map<String, Value> = LIMIT_KEYS
        .iter()
        .filter_map(|(name, key)| o.get(*name).map(|v| (key.to_string(), v.clone())))
        .collect();
    if !updates.is_empty() {
        config::set_config(&updates)?;
    }
    sessions_space()
}

/// Remove the least recently used unpinned sessions past `sessions_keep`,
/// then more while all of them together are over `sessions_max_size`,
/// never `except` (the one just started). Returns the ids removed. A
/// session that can't be listed or removed is left alone.
fn apply_limits(except: &str) -> Vec<String> {
    let (keep, max, _, _) = session_limits();
    let Ok(all) = list_sessions() else {
        return Vec::new();
    };
    let mut removed: Vec<String> = Vec::new();
    if keep > 0 {
        for s in all
            .iter()
            .filter(|s| s["pinned"] != true)
            .skip(keep as usize)
        {
            let id = s["id"].as_str().unwrap_or_default();
            if id != except && remove_session(id).is_ok() {
                removed.push(id.to_string());
            }
        }
    }
    if max > 0 {
        let left: Vec<&Value> = all
            .iter()
            .filter(|s| !removed.iter().any(|r| s["id"] == r.as_str()))
            .collect();
        let mut total: u64 = left.iter().filter_map(|s| s["size"].as_u64()).sum();
        // The oldest first.
        for s in left.iter().rev() {
            if total <= max {
                break;
            }
            let id = s["id"].as_str().unwrap_or_default();
            if s["pinned"] == true || id == except {
                continue;
            }
            if remove_session(id).is_ok() {
                total = total.saturating_sub(s["size"].as_u64().unwrap_or(0));
                removed.push(id.to_string());
            }
        }
    }
    removed
}

/// `older_than` as the `updated` time sessions must be before: `30d` (days
/// ago), or a UTC date or time (`2026-11-01`, `2026-11-01T12:00:00Z`).
fn cutoff(older_than: &str) -> Result<String, HostError> {
    let t = older_than.trim();
    if let Some(days) = t.strip_suffix('d').and_then(|n| n.parse::<u64>().ok()) {
        return Ok(utc_iso(now_secs().saturating_sub(days * 86_400)));
    }
    let b = t.as_bytes();
    let date = b.len() >= 10
        && b[..10].iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
        && (b.len() == 10 || b[10] == b'T');
    if !date {
        return Err(HostError::Invalid(format!(
            "older than {t:?}: give a number of days (30d) or a UTC date (2026-11-01)"
        )));
    }
    Ok(t.to_string())
}

/// Delete several sessions: the ones named in `ids` (pinned or not), and
/// every unpinned one last used before `older_than` (see [`cutoff`]).
/// With `dry_run`, only says what would go. Returns `{removed: [id…],
/// freed: bytes, kept_pinned: [id…] (old enough, but pinned), dry_run}`.
pub fn remove_sessions(
    ids: &[String],
    older_than: Option<&str>,
    dry_run: bool,
) -> Result<Value, HostError> {
    let all = list_sessions()?;
    for id in ids {
        session_dir(id)?;
        if !all.iter().any(|s| s["id"] == id.as_str()) {
            return Err(HostError::Invalid(format!("no session {id:?}")));
        }
    }
    let before = older_than.map(cutoff).transpose()?;
    let mut removed: Vec<&Value> = Vec::new();
    let mut kept_pinned = Vec::new();
    for s in &all {
        let id = s["id"].as_str().unwrap_or_default();
        let named = ids.iter().any(|x| x == id);
        let old = before
            .as_deref()
            .is_some_and(|b| s["updated"].as_str().is_some_and(|u| u < b));
        if named {
            removed.push(s);
        } else if old && s["pinned"] == true {
            kept_pinned.push(id);
        } else if old {
            removed.push(s);
        }
    }
    if !dry_run {
        for s in &removed {
            remove_session(s["id"].as_str().unwrap_or_default())?;
        }
    }
    Ok(json!({
        "removed": removed.iter().map(|s| s["id"].clone()).collect::<Vec<_>>(),
        "freed": removed.iter().map(|s| s["size"].as_u64().unwrap_or(0)).sum::<u64>(),
        "kept_pinned": kept_pinned,
        "dry_run": dry_run,
    }))
}

/// The id of the most recently used session, if there is one.
pub fn latest_session_id() -> Result<Option<String>, HostError> {
    Ok(list_sessions()?
        .first()
        .and_then(|s| s["id"].as_str().map(String::from)))
}

/// Change a session: `patch` is `{title?, system?, add?: [participant…],
/// remove?: [participant id or label…], settings?: {participant: {path:
/// value | null}}, judge?, synthesizer?, auto_judge?, auto_synthesize?,
/// keep?, tools?: [preset…], participant_tools?: {participant: [preset…] |
/// null}, summary?: null, pinned?: bool}` (null removes a setting, the
/// judge, the synthesizer or the summary; a participant's tools null follows
/// the session's; a pinned session is never removed to keep the last
/// `sessions_keep`, and pinning alone doesn't move it up the list). Later turns use the changes;
/// earlier replies keep what they were sent with. Returns the session.
pub fn update_session(id: &str, patch: &Value) -> Result<Value, HostError> {
    let mut s = read_session(id)?;
    if let Some(v) = patch.get("pinned") {
        let on = v
            .as_bool()
            .ok_or_else(|| HostError::Invalid("pinned is true or false".into()))?;
        match s.as_object_mut() {
            Some(o) if on => {
                o.insert("pinned".into(), Value::Bool(true));
            }
            Some(o) => {
                o.remove("pinned");
            }
            None => {}
        }
    }
    // Pinning alone isn't using the session: it keeps its place in the list.
    let only_pin = patch
        .as_object()
        .is_some_and(|o| o.keys().all(|k| k == "pinned"));
    if let Some(t) = patch.get("title") {
        s["title"] = t.clone();
    }
    if let Some(sys) = patch.get("system") {
        s["system"] = sys.clone();
    }
    apply_review_settings(&mut s, patch)?;
    // `summary: null` stops sending the summary (the turns it covered are
    // sent again).
    if patch.get("summary").is_some_and(Value::is_null) {
        if let Some(o) = s.as_object_mut() {
            if o.remove("summary").is_some() {
                let n = o["turns"].as_array().map_or(0, Vec::len);
                o.insert("context_changed".into(), Value::from(n));
            }
        }
    }
    let find = |s: &Value, who: &str| -> Option<usize> {
        s["participants"]
            .as_array()?
            .iter()
            .position(|p| p["id"] == who || p["label"] == who)
    };
    let mut gone: Vec<String> = Vec::new();
    for who in patch
        .get("remove")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let i = find(&s, who)
            .ok_or_else(|| HostError::Invalid(format!("no participant {who:?} in this session")))?;
        let p = s["participants"].as_array_mut().unwrap().remove(i);
        gone.extend(p["id"].as_str().map(String::from));
    }
    for p in patch
        .get("add")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let taken: Vec<String> = s["participants"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x["id"].as_str().map(String::from))
            .collect();
        let p = complete_participant(p.clone(), &taken)?;
        s["participants"].as_array_mut().unwrap().push(p);
    }
    // Per participant: `{participant: [tool…] | null}` (null: the session's).
    if let Some(over) = patch.get("participant_tools").and_then(Value::as_object) {
        for (who, v) in over {
            let i = find(&s, who).ok_or_else(|| {
                HostError::Invalid(format!("no participant {who:?} in this session"))
            })?;
            s["participants"][i]["tools"] = if v.is_null() {
                Value::Null
            } else {
                Value::Array(tool_list(v)?)
            };
        }
    }
    if let Some(settings) = patch.get("settings").and_then(Value::as_object) {
        for (who, fields) in settings {
            let i = find(&s, who).ok_or_else(|| {
                HostError::Invalid(format!("no participant {who:?} in this session"))
            })?;
            let cur = s["participants"][i]["settings"]
                .as_object_mut()
                .expect("settings is an object");
            for (path, v) in fields.as_object().into_iter().flatten() {
                if v.is_null() {
                    cur.remove(path);
                } else {
                    cur.insert(path.clone(), v.clone());
                }
            }
        }
    }
    if s["participants"].as_array().is_none_or(Vec::is_empty) {
        return Err(HostError::Invalid(
            "a session needs at least one participant".into(),
        ));
    }
    if !only_pin {
        s["updated"] = Value::from(now_iso());
    }
    write_session(&s)?;
    // A removed agent's worktree goes with it (its replies' diffs stay).
    for pid in &gone {
        remove_worktrees(&s, Some(pid));
        if let Some(sid) = s["id"].as_str() {
            let _ = std::fs::remove_dir_all(own_folder(sid, pid));
        }
    }
    Ok(s)
}

/// Delete a session and its files, and its agents' worktrees and branches.
pub fn remove_session(id: &str) -> Result<(), HostError> {
    let dir = session_dir(id)?;
    if !dir.join("session.json").exists() {
        return Err(HostError::Invalid(format!("no session {id:?}")));
    }
    if dir.join("work").is_dir() {
        let s = read_session(id).unwrap_or_else(|_| json!({ "id": id }));
        remove_worktrees(&s, None);
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Agents that write (agent-design §4): a worktree each, a commit and a diff
// per turn, Apply.
// ---------------------------------------------------------------------------

/// Where agent `pid` of session `sid` works when it writes.
fn worktree_path(sid: &str, pid: &str) -> PathBuf {
    sessions_dir().join(sid).join("work").join(pid)
}

/// The branch of that worktree, in the workspace's repository.
fn worktree_branch(sid: &str, pid: &str) -> String {
    format!("lexi/{sid}/{pid}")
}

/// Remove the session's worktrees (only `pid`'s, when given) and their
/// branches. The repository is the workspace's (`workspace.repo`, saved
/// when the first was made).
fn remove_worktrees(s: &Value, only: Option<&str>) {
    let sid = s["id"].as_str().unwrap_or_default();
    let Ok(dir) = session_dir(sid) else {
        return;
    };
    let Ok(rd) = std::fs::read_dir(dir.join("work")) else {
        return;
    };
    let repo = s["workspace"]["repo"].as_str().map(PathBuf::from);
    for e in rd.flatten() {
        let pid = e.file_name().to_string_lossy().to_string();
        if only.is_some_and(|o| o != pid) || !e.path().is_dir() {
            continue;
        }
        crate::git::remove_worktree(repo.as_deref(), &e.path(), &worktree_branch(sid, &pid));
    }
}

/// Before a turn in a `write` session: the folder each agent works in — a
/// worktree of the workspace's repository, made at its first turn from
/// `workspace.base` (the repository's HEAD when the first one was made,
/// saved on `s` with `workspace.repo`) — or why it can't.
fn prepare_worktrees(s: &mut Value) -> std::collections::HashMap<String, Result<PathBuf, String>> {
    let mut out = std::collections::HashMap::new();
    if s["workspace"]["access"] != "write" {
        return out;
    }
    let agents: Vec<String> = s["participants"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| is_agent(p))
        .filter_map(|p| p["id"].as_str().map(String::from))
        .collect();
    if agents.is_empty() {
        return out;
    }
    let path = PathBuf::from(s["workspace"]["path"].as_str().unwrap_or_default());
    let (repo, prefix, head) = match crate::git::repo_of(&path) {
        Ok(x) => x,
        Err(e) => {
            for a in agents {
                out.insert(a, Err(e.clone()));
            }
            return out;
        }
    };
    let base = s["workspace"]["base"]
        .as_str()
        .map(String::from)
        .unwrap_or(head);
    s["workspace"]["base"] = Value::from(base.clone());
    s["workspace"]["repo"] = Value::from(repo.to_string_lossy().to_string());
    let sid = s["id"].as_str().unwrap_or_default().to_string();
    for pid in agents {
        let wt = worktree_path(&sid, &pid);
        let made = if wt.join(".git").exists() {
            Ok(())
        } else {
            crate::git::add_worktree(&repo, &wt, &worktree_branch(&sid, &pid), &base)
                .map_err(|e| format!("couldn't make the agent's worktree: {e}"))
        };
        // The workspace's own folder inside the worktree (joining "" would
        // add a trailing separator).
        let dir = if prefix.is_empty() {
            wt
        } else {
            wt.join(prefix.trim_end_matches('/'))
        };
        out.insert(pid, made.map(|_| dir));
    }
    out
}

/// After a `write` run: commit what the agent changed in its worktree
/// (`lexi: turn N`) and save the diff as `files/t<N>-<pid>.diff` — the
/// artifact `{type: diff, path, files, insertions, deletions, paths,
/// commit, parent}`, or None when nothing changed.
fn save_changes(
    workdir: &Path,
    files_dir: &Path,
    n: usize,
    pid: &str,
    label: &str,
) -> Result<Option<Value>, String> {
    let Some((commit, parent)) =
        crate::git::commit_all(workdir, &format!("lexi: turn {n} ({label})"))?
    else {
        return Ok(None);
    };
    let range = [parent.as_str(), commit.as_str()];
    let diff = crate::git::run(
        workdir,
        &["diff", "--binary", "--no-renames", range[0], range[1]],
    )?;
    let stat = crate::git::run(
        workdir,
        &["diff", "--numstat", "--no-renames", range[0], range[1]],
    )?;
    let (paths, ins, del) = crate::git::numstat(&stat);
    std::fs::create_dir_all(files_dir).map_err(|e| e.to_string())?;
    let file = files_dir.join(format!("t{n}-{pid}.diff"));
    std::fs::write(&file, diff).map_err(|e| e.to_string())?;
    Ok(Some(json!({
        "type": "diff",
        "path": file.to_string_lossy(),
        "files": paths.len(),
        "insertions": ins,
        "deletions": del,
        "paths": paths,
        "commit": commit,
        "parent": parent,
    })))
}

/// A reply's diff (the changes an agent made that turn), if it has one.
fn reply_diff(r: &Value) -> Option<&Value> {
    r["artifacts"]
        .as_array()?
        .iter()
        .find(|a| a["type"] == "diff")
}

// ---------------------------------------------------------------------------
// Agents in a session without a workspace (agent-design §13.4): a folder of
// their own, and the files they make in it attached to their replies.
// ---------------------------------------------------------------------------

/// The folder agent `pid` of session `sid` works in when the session has no
/// workspace: its own, kept across turns.
fn own_folder(sid: &str, pid: &str) -> PathBuf {
    sessions_dir().join(sid).join("own").join(pid)
}

/// At most this many files are attached to a reply, each at most this big.
const AGENT_FILES_MAX: usize = 20;
const AGENT_FILE_BYTES_MAX: u64 = 20 * 1024 * 1024;

/// Every file under `dir` (as a path inside it) with its length and mtime:
/// what the agent's folder held before a run. Hidden files and folders, and
/// `node_modules` and `__pycache__`, are left out.
fn folder_snapshot(dir: &Path) -> std::collections::BTreeMap<String, (u64, u64)> {
    let mut out = std::collections::BTreeMap::new();
    let mut stack = vec![(dir.to_path_buf(), String::new(), 0usize)];
    while let Some((d, rel, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name == "node_modules" || name == "__pycache__" {
                continue;
            }
            let rel = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            let Ok(m) = e.metadata() else {
                continue;
            };
            if m.is_dir() {
                if depth < 8 {
                    stack.push((e.path(), rel, depth + 1));
                }
            } else if m.is_file() && out.len() < 10_000 {
                out.insert(rel, (m.len(), mtime_ns(&m)));
            }
        }
    }
    out
}

/// What a file is, by its name: a picture's media type, or None.
fn picture_type(name: &str) -> Option<&'static str> {
    let ext = name.rsplit('.').next()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        _ => return None,
    })
}

/// After a run in an agent's own folder: the files it made or changed
/// (against `before`), copied to `files/t<N>-<pid>-<name>` — pictures as
/// `{type: image, path, media_type, name}`, anything else as `{type: file,
/// path, name, size}` — and warnings for any left out.
fn collect_own_files(
    dir: &Path,
    before: &std::collections::BTreeMap<String, (u64, u64)>,
    files_dir: &Path,
    n: usize,
    pid: &str,
) -> (Vec<Value>, Vec<String>) {
    let after = folder_snapshot(dir);
    let changed: Vec<(&String, u64)> = after
        .iter()
        .filter(|(k, v)| before.get(*k) != Some(*v))
        .map(|(k, v)| (k, v.0))
        .collect();
    let (mut out, mut warnings) = (Vec::new(), Vec::new());
    if changed.len() > AGENT_FILES_MAX {
        warnings.push(format!(
            "it made {} files: only the first {AGENT_FILES_MAX} are attached (the rest are in {})",
            changed.len(),
            dir.display()
        ));
    }
    for (rel, size) in changed.into_iter().take(AGENT_FILES_MAX) {
        if size > AGENT_FILE_BYTES_MAX {
            warnings.push(format!(
                "{rel} isn't attached: it's over {} MB (it's in {})",
                AGENT_FILE_BYTES_MAX / (1024 * 1024),
                dir.display()
            ));
            continue;
        }
        let flat: String = rel
            .chars()
            .map(|c| match c {
                '/' => '-',
                c if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') => c,
                _ => '_',
            })
            .collect();
        let dest = files_dir.join(format!("t{n}-{pid}-{flat}"));
        let copied =
            std::fs::create_dir_all(files_dir).and_then(|_| std::fs::copy(dir.join(rel), &dest));
        if let Err(e) = copied {
            warnings.push(format!("couldn't attach {rel}: {e}"));
            continue;
        }
        let path = dest.to_string_lossy().to_string();
        out.push(match picture_type(rel) {
            Some(media) => {
                json!({ "type": "image", "path": path, "media_type": media, "name": rel })
            }
            None => json!({ "type": "file", "path": path, "name": rel, "size": size }),
        });
    }
    (out, warnings)
}

/// What an agent is told the first time it runs in a folder of its own: it's
/// answering in a chat, and how to attach a picture or a file.
const OWN_FOLDER_NOTE: &str = "[You're answering in a chat, beside other assistants: there's no project to work on. Your last message is your answer, for the person who asked. Your current folder is yours: to give a picture, a chart or a file with your answer, save it there (pictures as PNG, JPEG, GIF, WebP or SVG) and it's shown with your answer.]";

/// "3 files, +41 −7".
fn diffstat_text(a: &Value) -> String {
    let n = a["files"].as_u64().unwrap_or(0);
    format!(
        "{n} file{}, +{} −{}",
        if n == 1 { "" } else { "s" },
        a["insertions"].as_u64().unwrap_or(0),
        a["deletions"].as_u64().unwrap_or(0)
    )
}

/// Put an agent's changes into the session's workspace (agent-design §4.3):
/// everything participant `who` (id or label) changed up to turn `turn`
/// (default the last) that hasn't been applied yet, with `git apply` at the
/// repository's top. Refused, changing nothing, when it doesn't apply
/// cleanly (the files changed there since). Nothing is committed: the
/// changes are left for you to look at and commit. With `dry_run`, only
/// checks. Returns `{participant, label, turn, workspace, files, insertions,
/// deletions, paths, applied, dry_run}`; the participant's `applied` (`{commit,
/// turn, at}`) says how far it's been applied, so applying a later turn adds
/// only what came after.
pub fn apply_changes(
    id: &str,
    turn: Option<usize>,
    who: &str,
    dry_run: bool,
) -> Result<Value, HostError> {
    let mut s = read_session(id)?;
    let i = turn_index(&s, turn)?;
    let pi = s["participants"]
        .as_array()
        .and_then(|ps| ps.iter().position(|p| p["id"] == who || p["label"] == who))
        .ok_or_else(|| HostError::Invalid(format!("no participant {who:?} in this session")))?;
    let p = s["participants"][pi].clone();
    let pid = p["id"].as_str().unwrap_or_default().to_string();
    let label = p["label"].as_str().unwrap_or(&pid).to_string();
    let diffs: Vec<(u64, Value)> = s["turns"]
        .as_array()
        .into_iter()
        .flatten()
        .take(i + 1)
        .filter_map(|t| {
            let r = t["replies"]
                .as_array()?
                .iter()
                .find(|r| r["participant"] == pid.as_str())?;
            let a = reply_diff(r).filter(|a| a["commit"].is_string())?;
            Some((t["n"].as_u64().unwrap_or(0), a.clone()))
        })
        .collect();
    let Some((last_n, last)) = diffs.last().cloned() else {
        return Err(HostError::Invalid(format!(
            "{label} made no changes up to turn {}",
            i + 1
        )));
    };
    let ws = s["workspace"]["path"]
        .as_str()
        .ok_or_else(|| HostError::Invalid("this session has no workspace folder".into()))?
        .to_string();
    let (repo, _, _) = crate::git::repo_of(Path::new(&ws)).map_err(HostError::Invalid)?;
    let target = last["commit"].as_str().unwrap_or_default().to_string();
    let ancestor =
        |a: &str, b: &str| crate::git::run(&repo, &["merge-base", "--is-ancestor", a, b]).is_ok();
    let from = match p["applied"]["commit"].as_str() {
        Some(a) if a == target || ancestor(&target, a) => {
            return Err(HostError::Invalid(format!(
                "{label}'s changes up to turn {last_n} are already in your workspace (applied through turn {})",
                p["applied"]["turn"]
            )))
        }
        Some(a) if ancestor(a, &target) => a.to_string(),
        _ => diffs[0].1["parent"].as_str().unwrap_or_default().to_string(),
    };
    let gone = |e: String| {
        HostError::Invalid(format!(
            "{label}'s changes aren't in the repository any more (its worktree was removed?): {e}"
        ))
    };
    let patch = crate::git::run(&repo, &["diff", "--binary", "--no-renames", &from, &target])
        .map_err(gone)?;
    let stat = crate::git::run(
        &repo,
        &["diff", "--numstat", "--no-renames", &from, &target],
    )
    .map_err(gone)?;
    let (paths, ins, del) = crate::git::numstat(&stat);
    crate::git::run_with(&repo, &["apply", "--check", "-"], Some(patch.as_bytes())).map_err(
        |e| {
            HostError::Invalid(format!(
                "{label}'s changes don't apply cleanly to {ws} (those files changed there since), so nothing was changed. git said: {e}"
            ))
        },
    )?;
    if !dry_run {
        crate::git::run_with(&repo, &["apply", "-"], Some(patch.as_bytes()))
            .map_err(HostError::Invalid)?;
        s["participants"][pi]["applied"] = json!({
            "commit": target,
            "turn": last_n,
            "at": now_iso(),
        });
        write_session(&s)?;
    }
    Ok(json!({
        "participant": pid,
        "label": label,
        "turn": last_n,
        "workspace": ws,
        "files": paths.len(),
        "insertions": ins,
        "deletions": del,
        "paths": paths,
        "applied": !dry_run,
        "dry_run": dry_run,
    }))
}

/// Choose turn `turn`'s carried reply (1-based): a participant's id or
/// label, or `synthesis`, or `null` to clear the choice. What later turns are sent changes;
/// earlier replies aren't re-run.
pub fn choose_reply(id: &str, turn: usize, who: Option<&str>) -> Result<Value, HostError> {
    let mut s = read_session(id)?;
    let n = s["turns"].as_array().map_or(0, Vec::len);
    if turn == 0 || turn > n {
        return Err(HostError::Invalid(format!(
            "this session has {n} turn{}",
            if n == 1 { "" } else { "s" }
        )));
    }
    let t = &mut s["turns"][turn - 1];
    match who {
        None => {
            t["carried"] = Value::Null;
        }
        Some("synthesis") => {
            if t["synthesis"]["status"] != "done" {
                return Err(HostError::Invalid(format!(
                    "turn {turn} has no synthesis to carry"
                )));
            }
            t["carried"] = json!({ "participant": "synthesis" });
        }
        Some(who) => {
            let r = t["replies"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|r| r["participant"] == who || r["label"] == who)
                .ok_or_else(|| {
                    HostError::Invalid(format!("turn {turn} has no reply from {who:?}"))
                })?;
            if r["status"] != "done" {
                return Err(HostError::Invalid(format!(
                    "{who}'s reply to turn {turn} didn't finish; choose another"
                )));
            }
            let pid = r["participant"].clone();
            t["carried"] = json!({ "participant": pid });
        }
    }
    let i = turn - 1;
    apply_keep(&mut s, i);
    s["updated"] = Value::from(now_iso());
    write_session(&s)?;
    Ok(s)
}

/// A reply that finished with something to show: text, or files (an image
/// model's reply has no text).
fn finished(r: &Value) -> bool {
    r["status"] == "done"
        && (r["text"].is_string() || r["artifacts"].as_array().is_some_and(|a| !a.is_empty()))
}

/// The reply a turn carries into the thread for participant `pid`: the one
/// you chose (or the synthesis), else the synthesis, else the judge's best,
/// else that participant's own, else the first that finished. None when no
/// reply finished (the turn is left out of the thread).
fn carried_of<'a>(turn: &'a Value, pid: &str) -> Option<&'a Value> {
    let synthesis = (turn["synthesis"]["status"] == "done").then_some(&turn["synthesis"]);
    let chosen = turn["carried"]["participant"].as_str();
    if chosen == Some("synthesis") {
        if let Some(t) = synthesis {
            return Some(t);
        }
    }
    let replies = turn["replies"].as_array()?;
    let done = |r: &&Value| finished(r);
    if let Some(r) =
        chosen.and_then(|c| replies.iter().filter(done).find(|r| r["participant"] == c))
    {
        return Some(r);
    }
    if let Some(t) = synthesis {
        return Some(t);
    }
    let best = turn["judgement"]["best"].as_str();
    best.and_then(|b| replies.iter().filter(done).find(|r| r["participant"] == b))
        .or_else(|| {
            replies
                .iter()
                .filter(done)
                .find(|r| r["participant"] == pid)
        })
        .or_else(|| replies.iter().find(done))
}

/// The image files a reply made, as saved (`{path, media_type,
/// revised_prompt}`), that are still there.
fn reply_images(r: &Value) -> Vec<&Value> {
    r["artifacts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| a["type"] == "image")
        .filter(|a| a["path"].as_str().is_some_and(|p| Path::new(p).is_file()))
        .collect()
}

/// A reply as text: its text, then a note for each image it made
/// (`[image: <revised prompt>]`; `attached` adds that the image itself
/// follows in the next message).
fn reply_text(r: &Value, attached: bool) -> String {
    let mut out = r["text"].as_str().unwrap_or("").to_string();
    for a in reply_images(r) {
        let what = a["revised_prompt"]
            .as_str()
            .or(a["name"].as_str())
            .filter(|x| !x.trim().is_empty())
            .unwrap_or("an image");
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&format!("[image: {what}]"));
        if attached && a["media_type"] != "image/svg+xml" {
            out.push_str(" (attached to the next message)");
        }
    }
    for a in r["artifacts"].as_array().into_iter().flatten() {
        if a["type"] == "file" {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&format!(
                "[file: {}]",
                a["name"].as_str().unwrap_or("a file")
            ));
        }
    }
    out
}

/// A reply's images that can be sent to a model (an SVG drawing can't: it's
/// sent as its text).
fn reply_raster_images(r: &Value) -> Vec<&Value> {
    reply_images(r)
        .into_iter()
        .filter(|a| a["media_type"] != "image/svg+xml")
        .collect()
}

/// A reply's images as message parts (`{type: image, data, media_type}`).
fn image_parts(r: &Value) -> Vec<Value> {
    use base64::prelude::*;
    reply_raster_images(r)
        .into_iter()
        .filter_map(|a| {
            let bytes = std::fs::read(a["path"].as_str()?).ok()?;
            Some(json!({
                "type": "image",
                "data": BASE64_STANDARD.encode(bytes),
                "media_type": a["media_type"].as_str().unwrap_or("image/png"),
            }))
        })
        .collect()
}

/// The text a turn carries into the thread for participant `pid` (images as
/// notes).
fn carried_text(turn: &Value, pid: &str) -> Option<String> {
    carried_of(turn, pid).map(|r| reply_text(r, false))
}

/// Where what's sent starts: the summary (when one is sent) and the index of
/// the first turn sent after it. Turns up to `pruned` are left out ("not
/// sent"); a summary covers turns up to its `through` (0: a summary of
/// another session) and is sent unless pruning went past it.
fn context_start(s: &Value) -> (Option<String>, usize) {
    let n = s["turns"].as_array().map_or(0, Vec::len);
    let pruned = (s["pruned"].as_u64().unwrap_or(0) as usize).min(n);
    let sum = &s["summary"];
    match (sum["text"].as_str(), sum["through"].as_u64()) {
        (Some(text), Some(th)) if th as usize >= pruned => {
            (Some(text.to_string()), (th as usize).min(n))
        }
        _ => (None, pruned),
    }
}

/// `parts` put before a message's content (text becomes a text part).
fn prepend_parts(m: &mut Value, parts: Vec<Value>) {
    if parts.is_empty() {
        return;
    }
    let mut content = match m.get("content") {
        Some(Value::String(t)) => vec![json!({ "type": "text", "text": t })],
        Some(Value::Array(a)) => a.clone(),
        _ => Vec::new(),
    };
    let mut out = parts;
    out.append(&mut content);
    m["content"] = Value::Array(out);
}

const SUMMARY_HEAD: &str = "[A summary of the conversation before this message]";

/// Which reply a turn carries, as shown: `{participant, why}` — `chosen`,
/// `synthesis`, `judge` — or null when each participant carries its own.
pub fn carried_reply(turn: &Value) -> Value {
    if let Some(c) = turn["carried"]["participant"].as_str() {
        return json!({ "participant": c, "why": "chosen" });
    }
    if turn["synthesis"]["status"] == "done" {
        return json!({ "participant": "synthesis", "why": "synthesis" });
    }
    if let Some(b) = turn["judgement"]["best"].as_str() {
        return json!({ "participant": b, "why": "judge" });
    }
    Value::Null
}

/// With `keep: carried`, a turn whose carried reply is settled (chosen,
/// synthesized or judged) drops the other replies' text, files and request
/// (their stats stay, for the scoreboard); `dropped: true` marks them.
fn apply_keep(s: &mut Value, i: usize) {
    if s["keep"] != "carried" {
        return;
    }
    let dir = session_dir(s["id"].as_str().unwrap_or_default()).ok();
    let t = &mut s["turns"][i];
    let carried = carried_reply(t);
    let Some(keep) = carried["participant"].as_str().map(String::from) else {
        return;
    };
    for r in t["replies"].as_array_mut().into_iter().flatten() {
        if r["participant"] == keep.as_str() || r["dropped"] == true {
            continue;
        }
        for a in r["artifacts"].as_array().into_iter().flatten() {
            if let (Some(d), Some(p)) = (&dir, a["path"].as_str()) {
                // Only files inside this session's folder.
                if std::path::Path::new(p).starts_with(d) {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
        if let Some(o) = r.as_object_mut() {
            o.remove("text");
            o.remove("artifacts");
            o.remove("request");
            o.insert("dropped".into(), Value::Bool(true));
        }
    }
}

/// The thread participant `pid` is sent for a new message: the system
/// prompt, the summary (when the session has one, before the first message
/// sent), every turn after what's summarized or pruned (your message and its
/// carried reply), then `message`. With `images` (the model takes images), a
/// carried reply's images go to it as image parts at the start of the next
/// message (assistant messages can't carry images on most APIs); else they
/// are notes in the reply's text. `{system?, messages}`
/// (`lexi_core::lower_thread`).
pub fn session_thread(s: &Value, pid: &str, message: &Value, images: bool) -> Value {
    let (summary, start) = context_start(s);
    let mut messages = Vec::new();
    let mut pending: Vec<Value> = Vec::new();
    for t in s["turns"].as_array().into_iter().flatten().skip(start) {
        if let Some(r) = carried_of(t, pid) {
            let mut user = t["message"].clone();
            prepend_parts(&mut user, std::mem::take(&mut pending));
            messages.push(user);
            let parts = if images { image_parts(r) } else { Vec::new() };
            messages
                .push(json!({ "role": "assistant", "content": reply_text(r, !parts.is_empty()) }));
            pending = parts;
        }
    }
    let mut last = message.clone();
    prepend_parts(&mut last, pending);
    messages.push(last);
    if let Some(text) = summary {
        prepend_parts(
            &mut messages[0],
            vec![
                json!({ "type": "text", "text": format!("{SUMMARY_HEAD}\n{text}\n\n[The message]") }),
            ],
        );
    }
    let mut thread = json!({ "messages": messages });
    if let Some(sys) = s["system"].as_str().filter(|x| !x.trim().is_empty()) {
        thread["system"] = Value::from(sys);
    }
    thread
}

/// The output a participant asks for: none (its model decides, else text),
/// or `image` for a provider with no model named whose APIs make only
/// images (an image provider's default model).
fn participant_output(p: &Value) -> Option<String> {
    if p["model"].is_string() {
        return None;
    }
    let provider = p["provider"].as_str().unwrap_or_default();
    let key = p["key"].as_str().map(String::from);
    config::with_key_sync(key, || {
        let text = crate::models::resolve_model(provider, None, None).is_ok();
        (!text && crate::models::resolve_model(provider, None, Some("image")).is_ok())
            .then(|| "image".to_string())
    })
}

/// What a participant's model can do here: `(takes_images, takes_thread,
/// context_window, model)` — `takes_thread` is false for an API that takes no
/// conversation (an image API: it gets the message alone).
fn participant_caps(p: &Value) -> (bool, bool, Option<u64>, Option<String>) {
    // An agent keeps its own conversation and context (agent-design §5.4).
    if is_agent(p) {
        return (false, false, None, p["model"].as_str().map(String::from));
    }
    let provider = p["provider"].as_str().unwrap_or_default();
    let key = p["key"].as_str().map(String::from);
    let model = p["model"].as_str();
    let output = participant_output(p);
    match config::with_key_sync(key, || {
        crate::models::resolve_model(provider, model, output.as_deref())
    }) {
        Ok(r) => (
            r.has_tag("in:image"),
            r.effective.get("messages_mapping").is_some(),
            r.limits.get("context_window").and_then(Value::as_u64),
            Some(r.model.clone()),
        ),
        Err(_) => (false, true, None, model.map(String::from)),
    }
}

/// What happens while a turn runs, for showing it as it goes.
#[derive(Debug, Clone)]
pub enum SessionEvent {
    /// A participant's request started.
    Started { participant: String, label: String },
    /// Streamed text from a participant.
    Delta { participant: String, text: String },
    /// What a participant's provider is doing (`🔍 searching the web`).
    Activity { participant: String, label: String },
    /// A participant's reply finished (or failed): the reply as saved.
    Done { reply: Value },
    /// A turn was judged (or the judge failed): the judgement as saved.
    Judged { turn: usize, judgement: Value },
    /// A turn was synthesized (or that failed): the synthesis as saved.
    Synthesized { turn: usize, synthesis: Value },
}

/// A request's settings as `--set` paths.
fn settings_paths(settings: &Value) -> Vec<(String, Value)> {
    settings
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// Send one participant's reply to `message`, timing it.
async fn run_participant<F: FnMut(SessionEvent)>(
    s: &Value,
    p: &Value,
    message: &Value,
    files: &Path,
    workdirs: &std::collections::HashMap<String, Result<PathBuf, String>>,
    agent_slots: &tokio::sync::Semaphore,
    on_event: &Mutex<F>,
) -> Value {
    if is_agent(p) {
        let dir = p["id"].as_str().and_then(|id| workdirs.get(id));
        return run_agent_participant(s, p, message, files, dir, agent_slots, on_event).await;
    }
    let pid = p["id"].as_str().unwrap_or_default().to_string();
    let tools = wanted_tools(s, p);
    let (images, takes_thread, _, _) = participant_caps(p);
    let thread = if takes_thread {
        session_thread(s, &pid, message, images)
    } else {
        // An image API gets the message (and the system prompt) alone.
        let mut t = json!({ "messages": [message] });
        if let Some(sys) = s["system"].as_str().filter(|x| !x.trim().is_empty()) {
            t["system"] = Value::from(sys);
        }
        t
    };
    run_request(p, thread, &tools, files, on_event).await
}

/// What agent `pid` is sent for a new message (agent-design §5): the
/// message alone when it carried on from its own answer; with the answer the
/// conversation continued from when that was someone else's; with the whole
/// conversation so far when it hasn't run in this session yet.
fn agent_message(s: &Value, pid: &str, message: &Value, resumes: bool, own: bool) -> String {
    let text = message_text(message);
    let turns = s["turns"].as_array().cloned().unwrap_or_default();
    if !resumes {
        // Its first run here (or in this folder): what it needs to know.
        let note = if own {
            format!("{OWN_FOLDER_NOTE}\n\n")
        } else {
            String::new()
        };
        if turns.is_empty() && context_start(s).0.is_none() {
            return format!("{note}{text}");
        }
        let convo = conversation_text(s, turns.len());
        return format!(
            "{note}[The conversation so far]\n{}\n[The message]\n{text}",
            convo.trim_end()
        );
    }
    let Some(last) = turns.last() else {
        return text;
    };
    match carried_of(last, pid) {
        Some(r) if r["participant"] != pid => {
            let who = r["label"]
                .as_str()
                .filter(|l| !l.is_empty())
                .or(r["participant"].as_str())
                .unwrap_or("another participant");
            let changes = reply_diff(r)
                .map(|a| {
                    format!(
                        "\n\n[{who} also changed {} in its own copy of the project; yours doesn't have those changes.]",
                        diffstat_text(a)
                    )
                })
                .unwrap_or_default();
            format!(
                "[The conversation continued from another answer to your last turn — {who}'s:]\n{}{changes}\n\n[The message]\n{text}",
                reply_text(r, false).trim()
            )
        }
        _ => text,
    }
}

/// The value of a Lexi key an agent participant bills (`claude-code#work`):
/// `key` of the agent's provider (`""` the unnamed one).
fn agent_key(provider: &str, key: &str) -> Result<String, HostError> {
    let providers = config::load_providers()?;
    let entry = providers
        .pointer(&format!("/providers/{provider}"))
        .cloned()
        .ok_or_else(|| HostError::UnknownProvider(provider.to_string()))?;
    config::with_key_sync(Some(key.to_string()), || {
        config::resolve_api_key(provider, &entry)
    })
}

/// The agent session `pid` resumes, and what it had cost so far: from its
/// last reply that has one — when that ran in `workdir` (an agent's
/// sessions belong to the folder they ran in, so after the session's folder
/// changes it starts afresh).
fn agent_resume(s: &Value, pid: &str, workdir: &str) -> (Option<String>, Option<f64>) {
    let last = s["turns"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .flat_map(|t| t["replies"].as_array().into_iter().flatten())
        .find(|r| r["participant"] == pid && r["agent"]["session_id"].is_string())
        .filter(|r| {
            r["request"]["workdir"]
                .as_str()
                .is_none_or(|w| w == workdir)
        });
    match last {
        Some(r) => (
            r["agent"]["session_id"].as_str().map(String::from),
            r["agent"]["cost_total"].as_f64(),
        ),
        None => (None, None),
    }
}

/// One turn for a coding agent (agent-design §3, §7): a run of its CLI in
/// the session's workspace, resuming its own session; its steps go out as
/// `Activity`, its live text as `Delta`. The reply-shaped result, failures
/// included: `{…, kind: agent, text, steps, agent: {session_id, workspace,
/// access, turns, cost_usd, cost_total}, denied?, stats, request: {argv,
/// workdir}}`.
async fn run_agent_participant<F: FnMut(SessionEvent)>(
    s: &Value,
    p: &Value,
    message: &Value,
    files: &Path,
    workdir: Option<&Result<PathBuf, String>>,
    agent_slots: &tokio::sync::Semaphore,
    on_event: &Mutex<F>,
) -> Value {
    let emit = |ev: SessionEvent| {
        if let Ok(mut f) = on_event.lock() {
            f(ev);
        }
    };
    let pid = p["id"].as_str().unwrap_or_default().to_string();
    let label = p["label"].as_str().unwrap_or_default().to_string();
    let provider = p["provider"].as_str().unwrap_or_default().to_string();
    let start = Instant::now();
    emit(SessionEvent::Started {
        participant: pid.clone(),
        label: label.clone(),
    });
    let mut reply = json!({
        "participant": pid,
        "label": label,
        "provider": provider,
        "key": p["key"],
        "kind": "agent",
        "model": p["model"],
        "settings": p["settings"],
        "started": now_iso(),
    });
    let fail = |mut reply: Value, e: String| {
        reply["status"] = Value::from("error");
        reply["error"] = Value::from(e);
        reply["stats"] = json!({ "total_ms": start.elapsed().as_millis() as u64 });
        reply["finished"] = Value::from(now_iso());
        reply
    };
    let Some((api, def)) = crate::agent::agent_api(&provider) else {
        return fail(reply, format!("{provider} isn't an agent provider"));
    };
    reply["api"] = Value::from(api);
    // Named with a key of Lexi's (claude-code#work): that key is billed,
    // not the CLI's sign-in (§6).
    let api_key = match p["key"].as_str() {
        Some(k) => match agent_key(&provider, k) {
            Ok(v) => Some(v),
            Err(e) => return fail(reply, e.to_string()),
        },
        None => None,
    };
    // No workspace: a folder of its own, which it may write in (§13.4).
    let empty = Map::new();
    let ws = s["workspace"].as_object().unwrap_or(&empty);
    let own = if ws.is_empty() {
        let d = own_folder(s["id"].as_str().unwrap_or_default(), &pid);
        if let Err(e) = std::fs::create_dir_all(&d) {
            return fail(reply, format!("couldn't make the agent's folder: {e}"));
        }
        Some(d)
    } else {
        None
    };
    // With write access, its own worktree; else the folder itself.
    let writes = ws.get("access").and_then(Value::as_str) == Some("write");
    let dir = if writes {
        match workdir {
            Some(Ok(d)) => Some(d.clone()),
            Some(Err(e)) => return fail(reply, e.clone()),
            None => return fail(reply, "the agent has no worktree to work in".into()),
        }
    } else {
        None
    };
    let folder = match (&own, &dir) {
        (Some(d), _) | (None, Some(d)) => d.to_string_lossy().to_string(),
        _ => ws
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    };
    let mut warnings = Vec::new();
    if message["content"]
        .as_array()
        .is_some_and(|a| a.iter().any(|x| x["type"] != "text"))
    {
        warnings.push("agents get the message's text only so far (not its images)".to_string());
    }
    // Wait for a free slot (`agents_parallel`); the run's time starts here.
    let _permit = match agent_slots.try_acquire() {
        Ok(p) => Some(p),
        Err(_) => {
            emit(SessionEvent::Activity {
                participant: pid.clone(),
                label: match agents_parallel() {
                    1 => "Waiting: one agent runs at a time (agents_parallel)".to_string(),
                    n => format!("Waiting: {n} agents run at a time (agents_parallel)"),
                },
            });
            agent_slots.acquire().await.ok()
        }
    };
    let start = Instant::now();
    let (resume, cost_before) = agent_resume(s, &pid, &folder);
    let before = own.as_deref().map(folder_snapshot);
    let mut req = json!({
        "message": agent_message(s, &pid, message, resume.is_some(), own.is_some()),
        "workspace": folder,
        "access": if own.is_some() {
            Value::from("write")
        } else {
            ws.get("access").cloned().unwrap_or(Value::from("read"))
        },
        "model": p["model"],
        "agent_session": resume,
        "system": s["system"],
        "settings": p["settings"],
    });
    if let Some(k) = api_key {
        req["api_key"] = Value::from(k);
    }
    let first = Mutex::new(None::<Instant>);
    let result = crate::agent::run_agent(&def, &req, |ev| match ev {
        crate::agent::AgentEvent::Delta(t) => {
            if let Ok(mut f) = first.lock() {
                f.get_or_insert_with(Instant::now);
            }
            emit(SessionEvent::Delta {
                participant: pid.clone(),
                text: t,
            });
        }
        crate::agent::AgentEvent::Step(l) => emit(SessionEvent::Activity {
            participant: pid.clone(),
            label: l,
        }),
    })
    .await;
    let total = start.elapsed();
    let mut out = match result {
        Ok(o) => o,
        Err(e) => {
            if !warnings.is_empty() {
                reply["warnings"] = json!(warnings);
            }
            return fail(reply, e.to_string());
        }
    };
    let meta = std::mem::take(&mut out["metadata"]);
    reply["request"] = out["request"].take();
    reply["text"] = out["text"].take();
    reply["steps"] = out["steps"].take();
    let cost_total = meta["cost_usd"].as_f64();
    let same_session = resume.is_some() && out["session_id"].as_str() == resume.as_deref();
    let cost = cost_total.map(|c| {
        let before = if same_session {
            cost_before.unwrap_or(0.0)
        } else {
            0.0
        };
        ((c - before).max(0.0) * 1_000_000.0).round() / 1_000_000.0
    });
    reply["agent"] = json!({
        "session_id": out["session_id"],
        "workspace": ws.get("path"),
        "access": ws.get("access"),
        "turns": meta["turns"],
        "cost_usd": cost,
        "cost_total": cost_total,
    });
    if let (Some(d), Some(before)) = (&own, &before) {
        // The pictures and files it made in its folder (a failed run's too).
        reply["agent"]["folder"] = Value::from(d.to_string_lossy().to_string());
        let n = s["turns"].as_array().map_or(0, Vec::len) + 1;
        let (made, w) = collect_own_files(d, before, files, n, &pid);
        if !made.is_empty() {
            reply["artifacts"] = Value::Array(made);
        }
        warnings.extend(w);
    }
    if let Some(d) = &dir {
        // What it changed this turn, committed in its worktree (a failed
        // run's changes too: they're what the next turn builds on).
        reply["agent"]["worktree"] = Value::from(d.to_string_lossy().to_string());
        let n = s["turns"].as_array().map_or(0, Vec::len) + 1;
        match save_changes(d, files, n, &pid, &label) {
            Ok(Some(a)) => reply["artifacts"] = json!([a]),
            Ok(None) => {}
            Err(e) => warnings.push(format!("couldn't save its changes: {e}")),
        }
    }
    if let Some(d) = meta["denied"].as_array().filter(|d| !d.is_empty()) {
        reply["denied"] = Value::Array(d.clone());
    }
    let mut stats = Map::new();
    stats.insert("total_ms".into(), Value::from(total.as_millis() as u64));
    if let Some(f) = first.lock().ok().and_then(|f| *f) {
        stats.insert(
            "first_token_ms".into(),
            Value::from(f.duration_since(start).as_millis() as u64),
        );
    }
    for k in ["input_tokens", "output_tokens"] {
        if let Some(n) = meta[k].as_u64() {
            stats.insert(k.into(), Value::from(n));
        }
    }
    reply["stats"] = Value::Object(stats);
    match out["error"].as_str() {
        Some(e) => {
            reply["status"] = Value::from("error");
            reply["error"] = Value::from(e);
        }
        None => reply["status"] = Value::from("done"),
    }
    if !warnings.is_empty() {
        reply["warnings"] = json!(warnings);
    }
    reply["finished"] = Value::from(now_iso());
    reply
}

/// Send `thread` to participant `p` (a participant, the judge or the
/// synthesizer) with the tool presets in `tools` its API has, timing it:
/// the reply-shaped result, failures included. The reply says which tools
/// it was sent with (`tools`), which its API lacks (`tools_missing`), and
/// the sources it cited (`sources`).
async fn run_request<F: FnMut(SessionEvent)>(
    p: &Value,
    thread: Value,
    tools: &[String],
    files: &Path,
    on_event: &Mutex<F>,
) -> Value {
    let emit = |ev: SessionEvent| {
        if let Ok(mut f) = on_event.lock() {
            f(ev);
        }
    };
    let pid = p["id"].as_str().unwrap_or_default().to_string();
    let label = p["label"].as_str().unwrap_or_default().to_string();
    let provider = p["provider"].as_str().unwrap_or_default().to_string();
    let key = p["key"].as_str().map(String::from);
    let started_at = now_iso();
    let start = Instant::now();
    emit(SessionEvent::Started {
        participant: pid.clone(),
        label: label.clone(),
    });
    let mut reply = json!({
        "participant": pid,
        "label": label,
        "provider": provider,
        "key": key,
        "settings": p["settings"],
        "started": started_at,
    });
    // The tools its API has (a tool preset of that name); the rest are noted.
    let model = p["model"].as_str().map(String::from);
    let output = participant_output(p);
    let eff = config::with_key_sync(key.clone(), || {
        crate::models::resolve_model(&provider, model.as_deref(), output.as_deref())
    })
    .map(|r| r.effective)
    .ok();
    let presets = eff
        .as_ref()
        .map(lexi_core::tool_preset_names)
        .unwrap_or_default();
    let (have, missing): (Vec<String>, Vec<String>) =
        tools.iter().cloned().partition(|t| presets.contains(t));
    if !have.is_empty() {
        reply["tools"] = json!(have);
    }
    if !missing.is_empty() {
        reply["tools_missing"] = json!(missing);
    }
    // A stream with no final response event loses what the response says
    // beyond its text (the sources a search found): with tools, such an API
    // is sent buffered.
    let keeps_raw = eff
        .as_ref()
        .is_some_and(|e| e.pointer("/response/stream/final_event").is_some());
    let stream = have.is_empty() || keeps_raw;
    let req = crate::ChatRequest {
        prompt: json!({ "prompt": "" }),
        thread: Some(thread),
        model,
        set_paths: settings_paths(&p["settings"]),
        tool_presets: have,
        output,
        ..Default::default()
    };
    // Stream where the API can (for the time to the first token).
    let prepared = config::with_key_sync(key.clone(), || {
        let buffered = || crate::prepare_chat(&provider, &req, crate::ChatMode::Buffered);
        if !stream {
            return buffered();
        }
        crate::prepare_chat(&provider, &req, crate::ChatMode::Stream).or_else(|e| match e {
            HostError::Unsupported(_) => buffered(),
            other => Err(other),
        })
    });
    let chat = match prepared {
        Ok(c) => c,
        Err(e) => {
            reply["status"] = Value::from("error");
            reply["error"] = Value::from(e.to_string());
            reply["stats"] = json!({ "total_ms": start.elapsed().as_millis() as u64 });
            reply["finished"] = Value::from(now_iso());
            return reply;
        }
    };
    reply["model"] = Value::from(chat.model.clone());
    reply["api"] = Value::from(chat.api.clone());
    reply["request"] = chat.body.clone();
    if !chat.warnings.is_empty() {
        reply["warnings"] = json!(chat.warnings);
    }
    let first = Mutex::new(None::<Instant>);
    let result = config::with_key(key, async {
        crate::run_chat(&chat, |ev| match ev {
            crate::StreamEvent::Delta(text) => {
                if let Ok(mut f) = first.lock() {
                    f.get_or_insert_with(Instant::now);
                }
                emit(SessionEvent::Delta {
                    participant: pid.clone(),
                    text: text.to_string(),
                });
            }
            crate::StreamEvent::Activity(label) if !label.is_empty() => {
                emit(SessionEvent::Activity {
                    participant: pid.clone(),
                    label: label.to_string(),
                });
            }
            _ => {}
        })
        .await
    })
    .await;
    let total = start.elapsed();
    let first = first.lock().ok().and_then(|f| *f);
    reply["finished"] = Value::from(now_iso());
    let mut stats = Map::new();
    stats.insert("total_ms".into(), Value::from(total.as_millis() as u64));
    if let Some(f) = first {
        stats.insert(
            "first_token_ms".into(),
            Value::from(f.duration_since(start).as_millis() as u64),
        );
    }
    match result {
        Ok(res) => {
            let d = chat.details(&res);
            for k in ["input_tokens", "output_tokens"] {
                if let Some(n) = d.metadata.get(k).and_then(Value::as_u64) {
                    stats.insert(k.into(), Value::from(n));
                }
            }
            if let Some(out) = d.metadata.get("output_tokens").and_then(Value::as_u64) {
                let gen = match first {
                    Some(f) => total.saturating_sub(f.duration_since(start)),
                    None => total,
                };
                let secs = gen.as_secs_f64();
                if secs > 0.0 && out > 0 {
                    let tps = (out as f64 / secs * 10.0).round() / 10.0;
                    stats.insert("tokens_per_sec".into(), Value::from(tps));
                }
            }
            if let Some(m) = d.metadata.get("model") {
                reply["model"] = m.clone();
            }
            if !d.sources.is_empty() {
                reply["sources"] = json!(d.sources);
            }
            if !d.activity.is_empty() {
                reply["activity"] = Value::from(d.activity.clone());
            }
            reply["text"] = Value::from(res.text.clone());
            match crate::generate::save_artifacts(&chat, &res, files).await {
                Ok(saved) => {
                    reply["artifacts"] = saved.iter().map(|a| a.to_value()).collect();
                }
                Err(e) => {
                    reply["warnings"] = json!([format!("couldn't save its files: {e}")]);
                }
            }
            reply["status"] = Value::from("done");
        }
        Err(e) => {
            reply["status"] = Value::from("error");
            reply["error"] = Value::from(e.to_string());
        }
    }
    reply["stats"] = Value::Object(stats);
    reply
}

/// Send a turn: `message` (`{role: user, content}`, text or parts) goes to
/// every participant at once, each with its own thread (§3.1) and settings.
/// `on_event` hears each start, streamed text and finish as they happen.
/// The turn — `{n, at, message, replies: [{participant, label, provider,
/// key, model, api, settings, status, text?, error?, artifacts?, stats:
/// {first_token_ms?, total_ms, input_tokens?, output_tokens?,
/// tokens_per_sec?}, started, finished, request}…], carried: null}` — is
/// saved and returned, failures included.
pub async fn send_turn<F: FnMut(SessionEvent)>(
    id: &str,
    message: &Value,
    on_event: F,
) -> Result<Value, HostError> {
    let mut s = read_session(id)?;
    let mut message = message.clone();
    message["role"] = Value::from("user");
    let text = lexi_core::message_ir::text_of(&lexi_core::message_from_dict(&message));
    if text.trim().is_empty() {
        return Err(HostError::Invalid("a turn needs a message".into()));
    }
    let n = s["turns"].as_array().map_or(0, Vec::len) + 1;
    let files = session_dir(id)?.join("files");
    let participants: Vec<Value> = s["participants"].as_array().cloned().unwrap_or_default();
    let events = Mutex::new(on_event);
    // Agents that write get their worktrees first, one at a time.
    let ws_before = s["workspace"].clone();
    let workdirs = prepare_worktrees(&mut s);
    if s["workspace"] != ws_before {
        // Where the worktrees start is kept even if this turn is stopped.
        write_session(&s)?;
    }
    let snapshot = s.clone();
    // At most `agents_parallel` agents run at once; models aren't limited.
    let agent_slots = tokio::sync::Semaphore::new(agents_parallel());
    let futures = participants.iter().map(|p| {
        run_participant(
            &snapshot,
            p,
            &message,
            &files,
            &workdirs,
            &agent_slots,
            &events,
        )
    });
    let mut replies = Vec::new();
    // Each finishes when it finishes; `Done` goes out in that order.
    let mut pending: futures_util::stream::FuturesUnordered<_> = futures.collect();
    use futures_util::StreamExt;
    while let Some(r) = pending.next().await {
        if let Ok(mut f) = events.lock() {
            f(SessionEvent::Done { reply: r.clone() });
        }
        replies.push(r);
    }
    drop(pending);
    // Saved in the participants' order.
    let order: Vec<&Value> = participants.iter().map(|p| &p["id"]).collect();
    replies.sort_by_key(|r| order.iter().position(|id| **id == r["participant"]));
    let turn = json!({
        "n": n,
        "at": now_iso(),
        "message": message,
        "replies": replies,
        "carried": null,
    });
    if s["title"].as_str().is_none_or(|t| t.trim().is_empty()) {
        let first: String = text.lines().next().unwrap_or("").chars().take(60).collect();
        s["title"] = Value::from(first.trim().to_string());
    }
    s["turns"].as_array_mut().unwrap().push(turn.clone());
    s["updated"] = Value::from(now_iso());
    write_session(&s)?;
    // Judging and synthesis after every turn, when the session says so (a
    // failure is kept on the turn, not raised).
    let done = turn["replies"]
        .as_array()
        .map_or(0, |r| r.iter().filter(|x| x["status"] == "done").count());
    let mut on_event = events.into_inner().unwrap_or_else(|p| p.into_inner());
    if done >= 2 {
        if s["auto_judge"] == true && s["judge"].is_object() {
            let _ = judge_turn(id, Some(n), &mut on_event).await;
        }
        if s["auto_synthesize"] == true && (s["synthesizer"].is_object() || s["judge"].is_object())
        {
            let _ = synthesize_turn(id, Some(n), &mut on_event).await;
        }
    }
    Ok(read_session(id)?["turns"][n - 1].clone())
}

// ---------------------------------------------------------------------------
// Judging and synthesis (§4, §5).
// ---------------------------------------------------------------------------

/// The judge's or synthesizer's instructions: `session-templates/<name>.md`
/// in the Lexi home when you've written one, else the shipped one.
fn review_template(name: &str) -> String {
    let mine = config::lexi_home()
        .join("session-templates")
        .join(format!("{name}.md"));
    if let Ok(t) = std::fs::read_to_string(&mine) {
        if !t.trim().is_empty() {
            return t;
        }
    }
    match name {
        "judge" => include_str!("../../lexi-core/sessions/judge.md").to_string(),
        "compress" => include_str!("../../lexi-core/sessions/compress.md").to_string(),
        _ => include_str!("../../lexi-core/sessions/synthesize.md").to_string(),
    }
}

/// A small pseudo-random order for `n` items (Fisher–Yates on a xorshift
/// seeded from the clock): the labels shouldn't follow the participants.
fn shuffled(n: usize) -> Vec<usize> {
    let mut x = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9)
        | 1;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let mut v: Vec<usize> = (0..n).collect();
    for i in (1..n).rev() {
        let j = (next() % (i as u64 + 1)) as usize;
        v.swap(i, j);
    }
    v
}

fn message_text(m: &Value) -> String {
    lexi_core::message_ir::text_of(&lexi_core::message_from_dict(m))
}

/// Message parts built up as text, with images between: text is gathered
/// into one text part until an image comes.
#[derive(Default)]
struct Parts {
    parts: Vec<Value>,
    text: String,
}

impl Parts {
    fn push_str(&mut self, t: &str) {
        self.text.push_str(t);
    }
    fn image(&mut self, part: Value) {
        self.flush();
        self.parts.push(part);
    }
    fn flush(&mut self) {
        if !self.text.is_empty() {
            let t = std::mem::take(&mut self.text);
            self.parts.push(json!({ "type": "text", "text": t }));
        }
    }
    /// The content: plain text when there are no images.
    fn content(mut self) -> Value {
        if self.parts.is_empty() {
            return Value::from(self.text);
        }
        self.flush();
        Value::Array(self.parts)
    }
}

/// The conversation before turn `i` as text, for a reviewer or a
/// summarizer: the summary (when it covers only earlier turns), then each
/// turn sent after it — the message and its carried reply (images as notes).
fn conversation_text(s: &Value, i: usize) -> String {
    let (summary, start) = context_start(s);
    let pruned = (s["pruned"].as_u64().unwrap_or(0) as usize).min(i);
    let (summary, start) = match summary {
        Some(t) if start <= i => (Some(t), start),
        _ => (None, pruned),
    };
    let mut out = String::new();
    if let Some(sys) = s["system"].as_str().filter(|x| !x.trim().is_empty()) {
        out.push_str(&format!("System prompt: {sys}\n\n"));
    }
    if let Some(t) = summary {
        out.push_str(&format!(
            "Summary of the conversation before this point: {t}\n\n"
        ));
    }
    for earlier in s["turns"]
        .as_array()
        .into_iter()
        .flatten()
        .take(i)
        .skip(start)
    {
        out.push_str(&format!("User: {}\n\n", message_text(&earlier["message"])));
        if let Some(a) = carried_text(earlier, "") {
            out.push_str(&format!("Assistant: {a}\n\n"));
        }
    }
    out
}

/// What the judge and the synthesizer read for turn `i`: the conversation
/// before it (with its carried replies), its message, and its finished
/// replies labelled A, B, … in a shuffled order — with their images when
/// `images` (the reviewer takes images; a turn with image replies is refused
/// otherwise). Returns the content (text, or parts) and the labels
/// (`label → participant`).
fn review_input(
    s: &Value,
    i: usize,
    images: bool,
    reviewer: &str,
) -> Result<(Parts, Vec<(String, String)>), HostError> {
    let t = &s["turns"][i];
    let done: Vec<&Value> = t["replies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| finished(r))
        .collect();
    if done.len() < 2 {
        return Err(HostError::Invalid(format!(
            "turn {} needs at least two finished replies to compare",
            i + 1
        )));
    }
    if !images && done.iter().any(|r| !reply_raster_images(r).is_empty()) {
        return Err(HostError::Invalid(format!(
            "turn {}'s replies include images, and {reviewer} doesn't take images: pick a model that does (in:image)",
            i + 1
        )));
    }
    let mut out = Parts::default();
    out.push_str("<conversation>\n");
    out.push_str(&conversation_text(s, i));
    out.push_str("</conversation>\n\n<message>\n");
    out.push_str(&message_text(&t["message"]));
    out.push_str("\n</message>\n");
    let mut labels = Vec::new();
    for (k, idx) in shuffled(done.len()).into_iter().enumerate() {
        let label = ((b'A' + k as u8) as char).to_string();
        let r = done[idx];
        let sources: Vec<&str> = r["sources"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        out.push_str(&format!(
            "\n<answer label=\"{label}\">\n{}",
            r["text"].as_str().unwrap_or("")
        ));
        let imgs = if images { image_parts(r) } else { Vec::new() };
        for part in imgs {
            out.push_str("\n");
            out.image(part);
        }
        if !sources.is_empty() {
            out.push_str(&format!("\nSources it cited:\n{}", sources.join("\n")));
        }
        if let Some(steps) = r["steps"].as_array().filter(|x| !x.is_empty()) {
            // A coding agent's work, in short (agent-design §8).
            let shown: Vec<&str> = steps.iter().filter_map(Value::as_str).take(40).collect();
            let more = steps.len().saturating_sub(shown.len());
            out.push_str(&format!(
                "\nWhat it did to answer ({} steps, as data):\n{}{}",
                steps.len(),
                shown.join("\n"),
                if more > 0 {
                    format!("\n… and {more} more")
                } else {
                    String::new()
                }
            ));
        }
        for a in r["artifacts"].as_array().into_iter().flatten() {
            // Files an agent made in its own folder (agent-design §13.4): an
            // SVG drawing's or a text file's contents, cut like a diff.
            let svg = a["type"] == "image" && a["media_type"] == "image/svg+xml";
            if !(svg || a["type"] == "file") {
                continue;
            }
            let name = a["name"].as_str().unwrap_or("a file");
            let text = a["path"]
                .as_str()
                .and_then(|p| std::fs::read(p).ok())
                .and_then(|b| String::from_utf8(b).ok());
            match text {
                Some(text) => {
                    let limit = agent_diff_chars();
                    out.push_str(&format!(
                        "\n{} {name} (as data):\n",
                        if svg {
                            "The picture it drew, as SVG,"
                        } else {
                            "The file it made,"
                        }
                    ));
                    if text.chars().count() > limit {
                        out.push_str(&text.chars().take(limit).collect::<String>());
                        out.push_str("\n… (cut here)");
                    } else {
                        out.push_str(&text);
                    }
                }
                None => out.push_str(&format!("\nIt made a file, {name} (not text).")),
            }
        }
        if let Some(a) = reply_diff(r) {
            // The changes it made (agent-design §8), cut to `agent_diff_chars`.
            out.push_str(&format!(
                "\nThe changes it made ({}, as data):\n",
                diffstat_text(a)
            ));
            let limit = agent_diff_chars();
            let text = a["path"]
                .as_str()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .unwrap_or_default();
            if text.chars().count() > limit {
                out.push_str(&text.chars().take(limit).collect::<String>());
                out.push_str("\n… (cut here)");
            } else {
                out.push_str(&text);
            }
        }
        out.push_str("\n</answer>\n");
        labels.push((label, r["participant"].as_str().unwrap_or("").to_string()));
    }
    Ok((out, labels))
}

/// How much of an agent's diff (or file) the judge and synthesizer read:
/// `agent_diff_chars` in config.json.
fn agent_diff_chars() -> usize {
    config::load_config()
        .ok()
        .and_then(|c| c.get("agent_diff_chars").and_then(config::whole_number))
        .unwrap_or(DEFAULT_AGENT_DIFF_CHARS) as usize
}

/// The judge's JSON verdict, wherever it sits in its reply (a code fence,
/// or text around it), mapped from labels to participants.
pub(crate) fn parse_judgement(text: &str, labels: &[(String, String)]) -> Result<Value, String> {
    let start = text.find('{').ok_or("there's no JSON object in it")?;
    let end = text.rfind('}').ok_or("there's no JSON object in it")?;
    let v: Value = serde_json::from_str(&text[start..=end])
        .map_err(|e| format!("its JSON doesn't parse: {e}"))?;
    let who = |label: &str| -> Option<String> {
        labels
            .iter()
            .find(|(l, _)| l.eq_ignore_ascii_case(label.trim()))
            .map(|(_, p)| p.clone())
    };
    let ranking: Vec<Value> = v["ranking"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| l.as_str().and_then(who))
        .map(Value::from)
        .collect();
    let best = v["best"]
        .as_str()
        .and_then(who)
        .or_else(|| ranking.first().and_then(|x| x.as_str().map(String::from)))
        .ok_or("it names no best answer")?;
    let per = |key: &str| -> Map<String, Value> {
        v[key]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(l, x)| who(l).map(|p| (p, x.clone())))
            .collect()
    };
    Ok(json!({
        "ranking": ranking,
        "best": best,
        "reasons": per("reasons"),
        "scores": per("scores"),
    }))
}

/// The session `id` and the index of turn `turn` (1-based; default the last).
fn turn_index(s: &Value, turn: Option<usize>) -> Result<usize, HostError> {
    let n = s["turns"].as_array().map_or(0, Vec::len);
    match turn.unwrap_or(n) {
        0 => Err(HostError::Invalid("this session has no turns yet".into())),
        k if k > n => Err(HostError::Invalid(format!("this session has {n} turns"))),
        k => Ok(k - 1),
    }
}

fn reviewer(p: &Value, id: &str, what: &str) -> Value {
    let mut r = p.clone();
    r["id"] = Value::from(id);
    r["settings"] = p.get("settings").cloned().unwrap_or_else(|| json!({}));
    r["label"] = Value::from(format!("{what} · {}", p["label"].as_str().unwrap_or("")));
    r
}

/// Judge turn `turn` (default the last) with the session's judge: it ranks
/// the finished replies (blind, shuffled labels) and says why. The
/// judgement — `{status, judge, model, at, labels: {A: participant},
/// ranking: [participant…], best, reasons: {participant: text}, scores:
/// {participant: 1–10}, stats}`, or `{status: error, error, text?}` — is
/// saved on the turn (replacing an earlier one) and returned.
pub async fn judge_turn<F: FnMut(SessionEvent)>(
    id: &str,
    turn: Option<usize>,
    on_event: F,
) -> Result<Value, HostError> {
    let s = read_session(id)?;
    let i = turn_index(&s, turn)?;
    let judge = s["judge"]
        .as_object()
        .map(|_| reviewer(&s["judge"], "judge", "Judge"))
        .ok_or_else(|| HostError::Invalid("pick a judge first (a provider and model)".into()))?;
    let (images, _, _, _) = participant_caps(&judge);
    let what = format!("the judge ({})", s["judge"]["label"].as_str().unwrap_or(""));
    let (input, labels) = review_input(&s, i, images, &what)?;
    let thread = json!({
        "system": review_template("judge"),
        "messages": [{ "role": "user", "content": input.content() }],
    });
    let events = Mutex::new(on_event);
    let r = run_request(
        &judge,
        thread,
        &[],
        &session_dir(id)?.join("files"),
        &events,
    )
    .await;
    let mut judgement = json!({
        "judge": s["judge"]["label"],
        "model": r["model"],
        "at": now_iso(),
        "labels": labels.iter().map(|(l, p)| (l.clone(), Value::from(p.clone()))).collect::<Map<_, _>>(),
        "stats": r["stats"],
    });
    if r["status"] != "done" {
        judgement["status"] = Value::from("error");
        judgement["error"] = r["error"].clone();
    } else {
        let text = r["text"].as_str().unwrap_or("");
        match parse_judgement(text, &labels) {
            Ok(v) => {
                judgement["status"] = Value::from("done");
                for (k, x) in v.as_object().unwrap() {
                    judgement[k] = x.clone();
                }
            }
            Err(e) => {
                judgement["status"] = Value::from("error");
                judgement["error"] = Value::from(format!(
                    "the judge's answer wasn't the verdict asked for: {e}"
                ));
                judgement["text"] = Value::from(text);
            }
        }
    }
    let mut s = read_session(id)?;
    s["turns"][i]["judgement"] = judgement.clone();
    apply_keep(&mut s, i);
    s["updated"] = Value::from(now_iso());
    write_session(&s)?;
    if let Ok(mut f) = events.lock() {
        f(SessionEvent::Judged {
            turn: i + 1,
            judgement: judgement.clone(),
        });
    }
    Ok(judgement)
}

/// Synthesize turn `turn` (default the last) with the session's synthesizer
/// (else its judge): one answer written from the finished replies (and the
/// judge's notes, when it was judged). Streamed as participant
/// `synthesis`. The synthesis — reply-shaped, `participant: "synthesis"` —
/// is saved on the turn (replacing an earlier one) and returned; it's the
/// reply the turn carries unless you chose another.
pub async fn synthesize_turn<F: FnMut(SessionEvent)>(
    id: &str,
    turn: Option<usize>,
    on_event: F,
) -> Result<Value, HostError> {
    let s = read_session(id)?;
    let i = turn_index(&s, turn)?;
    let who = if s["synthesizer"].is_object() {
        &s["synthesizer"]
    } else {
        &s["judge"]
    };
    if !who.is_object() {
        return Err(HostError::Invalid(
            "pick a synthesizer (or a judge) first: a provider and model".into(),
        ));
    }
    let synth = reviewer(who, "synthesis", "Synthesis");
    let (images, _, _, _) = participant_caps(&synth);
    let what = format!("the synthesizer ({})", who["label"].as_str().unwrap_or(""));
    let (mut input, labels) = review_input(&s, i, images, &what)?;
    let j = &s["turns"][i]["judgement"];
    if j["status"] == "done" {
        // The judge's notes, under the labels this input uses.
        let notes: Vec<String> = labels
            .iter()
            .filter_map(|(l, p)| {
                j["reasons"][p.as_str()].as_str().map(|why| {
                    let score = j["scores"][p.as_str()]
                        .as_u64()
                        .map(|n| format!(" ({n}/10)"))
                        .unwrap_or_default();
                    format!("{l}{score}: {why}")
                })
            })
            .collect();
        if !notes.is_empty() {
            input.push_str(&format!(
                "\n<judgement>\n{}\n</judgement>\n",
                notes.join("\n")
            ));
        }
    }
    let thread = json!({
        "system": review_template("synthesize"),
        "messages": [{ "role": "user", "content": input.content() }],
    });
    let events = Mutex::new(on_event);
    let mut r = run_request(
        &synth,
        thread,
        &[],
        &session_dir(id)?.join("files"),
        &events,
    )
    .await;
    r["by"] = who["label"].clone();
    if let Some(o) = r.as_object_mut() {
        o.remove("request");
    }
    let mut s = read_session(id)?;
    s["turns"][i]["synthesis"] = r.clone();
    apply_keep(&mut s, i);
    s["updated"] = Value::from(now_iso());
    write_session(&s)?;
    if let Ok(mut f) = events.lock() {
        f(SessionEvent::Synthesized {
            turn: i + 1,
            synthesis: r.clone(),
        });
    }
    Ok(r)
}

// ---------------------------------------------------------------------------
// Nearing a model's limit (§3.6): the estimate, compress, prune.
// ---------------------------------------------------------------------------

/// About how many tokens a thread is: its text at four characters a token,
/// and 1,600 for each image.
fn estimate_tokens(thread: &Value) -> u64 {
    let chars = |v: &Value| v.as_str().map_or(0, |t| t.chars().count() as u64);
    let mut chars_n = chars(&thread["system"]);
    let mut images = 0u64;
    for m in thread["messages"].as_array().into_iter().flatten() {
        match &m["content"] {
            Value::String(t) => chars_n += t.chars().count() as u64,
            Value::Array(parts) => {
                for p in parts {
                    if p["type"] == "image" {
                        images += 1;
                    } else {
                        chars_n += chars(&p["text"]);
                    }
                }
            }
            _ => {}
        }
    }
    chars_n.div_ceil(4) + images * 1600
}

/// The share of a model's window past which the session says it's near
/// the limit.
pub const NEAR_LIMIT: f64 = 0.8;

/// How close each participant's next request is to its model's context
/// window: `{participants: [{participant, label, model, tokens, window?,
/// share?, from}], unknown: [label…], near: bool, worst?: {participant,
/// label, model, tokens, window, share}, threshold}`. `tokens` is what the
/// next turn would send with `message` (none: an empty one): the last
/// reply's reported input tokens plus what's been added since (`from:
/// "reported"`), else an estimate from the thread's length (`from:
/// "estimate"`: four characters a token). `window` is the model's
/// `context_window` (its catalog entry, or `limits` on a configured model);
/// a participant whose window isn't known is in `unknown` and isn't
/// counted. An image API takes no conversation and isn't listed. No network
/// I/O.
pub fn session_usage(id: &str, message: Option<&str>) -> Result<Value, HostError> {
    let s = read_session(id)?;
    let msg = json!({ "role": "user", "content": message.unwrap_or("") });
    let turns = s["turns"].as_array().cloned().unwrap_or_default();
    let changed = s["context_changed"].as_u64() == Some(turns.len() as u64);
    let mut list = Vec::new();
    let mut unknown = Vec::new();
    let mut worst: Option<Value> = None;
    let mut agents = Vec::new();
    for p in s["participants"].as_array().into_iter().flatten() {
        let pid = p["id"].as_str().unwrap_or_default();
        if is_agent(p) {
            // It manages its own context (agent-design §5.4).
            agents.push(p["label"].clone());
            continue;
        }
        let (images, takes_thread, window, model) = participant_caps(p);
        if !takes_thread {
            continue;
        }
        let thread = session_thread(&s, pid, &msg, images);
        // The last turn's reply from this participant, when it reported its
        // input and nothing (a search's results, a compress) skews it.
        let reported = turns.last().and_then(|t| {
            let r = t["replies"]
                .as_array()?
                .iter()
                .find(|r| r["participant"] == pid)?;
            if changed || r["tools"].is_array() {
                return None;
            }
            let input = r["stats"]["input_tokens"].as_u64()?;
            let (carried, imgs) = carried_of(t, pid)
                .map(|c| {
                    let n = if images {
                        reply_raster_images(c).len()
                    } else {
                        0
                    };
                    (reply_text(c, n > 0), n as u64)
                })
                .unwrap_or_default();
            let added = estimate_tokens(&json!({ "messages": [{ "content": carried }, msg] }));
            Some(input + added + imgs * 1600)
        });
        let (tokens, from) = match reported {
            Some(n) => (n, "reported"),
            None => (estimate_tokens(&thread), "estimate"),
        };
        let mut row = json!({
            "participant": pid,
            "label": p["label"],
            "model": model,
            "tokens": tokens,
            "from": from,
        });
        match window.filter(|w| *w > 0) {
            Some(w) => {
                let share = tokens as f64 / w as f64;
                row["window"] = Value::from(w);
                row["share"] = Value::from((share * 1000.0).round() / 1000.0);
                if worst
                    .as_ref()
                    .is_none_or(|x| x["share"].as_f64().unwrap_or(0.0) < share)
                {
                    worst = Some(row.clone());
                }
            }
            None => unknown.push(p["label"].clone()),
        }
        list.push(row);
    }
    let near = worst
        .as_ref()
        .is_some_and(|w| w["share"].as_f64().unwrap_or(0.0) >= NEAR_LIMIT);
    Ok(json!({
        "participants": list,
        "unknown": unknown,
        "agents": agents,
        "near": near,
        "worst": worst,
        "threshold": NEAR_LIMIT,
    }))
}

/// The model that writes summaries: `with` (a participant spec), else the
/// session's synthesizer, else its judge, else its first participant.
fn summarizer(s: &Value, with: Option<&Value>) -> Result<Value, HostError> {
    let p = match with {
        Some(w) => {
            let mut w = w.clone();
            w["id"] = Value::from("summary");
            complete_participant(w, &[])?
        }
        None => [&s["synthesizer"], &s["judge"]]
            .into_iter()
            .chain(s["participants"].as_array().into_iter().flatten())
            .find(|x| x.is_object() && !is_agent(x))
            .cloned()
            .ok_or_else(|| {
                HostError::Invalid(
                    "this session has no model to write the summary (agents don't): name one"
                        .into(),
                )
            })?,
    };
    if is_agent(&p) {
        return Err(HostError::Invalid(
            "an agent can't write the summary: name a model".into(),
        ));
    }
    Ok(reviewer(&p, "summary", "Summary"))
}

/// Summarize turns `from..upto` (0-based, end exclusive) of `s` — and the
/// summary before them, when one is sent — with `p`: the summary object
/// (`{text, by, model, at, stats}`).
async fn summarize<F: FnMut(SessionEvent)>(
    s: &Value,
    upto: usize,
    p: &Value,
    on_event: F,
) -> Result<Value, HostError> {
    let (summary, start) = context_start(s);
    let mut input = String::new();
    if let Some(t) = summary {
        input.push_str(&format!("<summary>\n{t}\n</summary>\n\n"));
    }
    input.push_str("<conversation>\n");
    if let Some(sys) = s["system"].as_str().filter(|x| !x.trim().is_empty()) {
        input.push_str(&format!("System prompt: {sys}\n\n"));
    }
    for t in s["turns"]
        .as_array()
        .into_iter()
        .flatten()
        .take(upto)
        .skip(start)
    {
        input.push_str(&format!("User: {}\n\n", message_text(&t["message"])));
        if let Some(a) = carried_text(t, "") {
            input.push_str(&format!("Assistant: {a}\n\n"));
        }
    }
    input.push_str("</conversation>\n");
    let thread = json!({
        "system": review_template("compress"),
        "messages": [{ "role": "user", "content": input }],
    });
    let id = s["id"].as_str().unwrap_or_default();
    let events = Mutex::new(on_event);
    let r = run_request(p, thread, &[], &session_dir(id)?.join("files"), &events).await;
    let text = r["text"].as_str().unwrap_or("").trim().to_string();
    if r["status"] != "done" || text.is_empty() {
        let why = r["error"].as_str().unwrap_or("it wrote nothing");
        return Err(HostError::Invalid(format!(
            "the summary failed ({}): {why}",
            p["label"].as_str().unwrap_or("")
        )));
    }
    Ok(json!({
        "text": text,
        "by": p["label"].as_str().unwrap_or("").trim_start_matches("Summary · "),
        "model": r["model"],
        "at": now_iso(),
        "stats": r["stats"],
    }))
}

/// Compress session `id`: a model (`with`, else the synthesizer, else the
/// judge, else the first participant) summarizes its oldest `turns` turns
/// (default: all but the last two, at least one) — with the summary before
/// them, when there is one — and the summary is what's sent from then on, before
/// the turns after it. The turns stay in the transcript (`summary.through`
/// says which are summarized). Returns the session.
pub async fn compress_session<F: FnMut(SessionEvent)>(
    id: &str,
    turns: Option<usize>,
    with: Option<&Value>,
    on_event: F,
) -> Result<Value, HostError> {
    let s = read_session(id)?;
    let n = s["turns"].as_array().map_or(0, Vec::len);
    if n == 0 {
        return Err(HostError::Invalid("this session has no turns yet".into()));
    }
    let upto = turns.unwrap_or_else(|| n.saturating_sub(2).max(1));
    if upto > n {
        return Err(HostError::Invalid(format!(
            "this session has {n} turn{}",
            if n == 1 { "" } else { "s" }
        )));
    }
    let (_, start) = context_start(&s);
    if upto <= start {
        return Err(HostError::Invalid(format!(
            "turns 1–{start} are already summarized or left out: compress more than {start}"
        )));
    }
    let p = summarizer(&s, with)?;
    let mut summary = summarize(&s, upto, &p, on_event).await?;
    summary["through"] = Value::from(upto);
    let mut s = read_session(id)?;
    s["summary"] = summary;
    s["context_changed"] = Value::from(n);
    s["updated"] = Value::from(now_iso());
    write_session(&s)?;
    Ok(s)
}

/// Leave session `id`'s oldest `turns` turns out of what's sent (0 sends
/// every turn again). They stay in the transcript, marked "not sent"; a
/// summary of turns up to there is left out too. Returns the session.
pub fn prune_session(id: &str, turns: usize) -> Result<Value, HostError> {
    let mut s = read_session(id)?;
    let n = s["turns"].as_array().map_or(0, Vec::len);
    if turns > n {
        return Err(HostError::Invalid(format!(
            "this session has {n} turn{}",
            if n == 1 { "" } else { "s" }
        )));
    }
    if turns == 0 {
        if let Some(o) = s.as_object_mut() {
            o.remove("pruned");
        }
    } else {
        s["pruned"] = Value::from(turns);
    }
    s["context_changed"] = Value::from(n);
    s["updated"] = Value::from(now_iso());
    write_session(&s)?;
    Ok(s)
}

/// Start a new session from a summary of session `id`: a model (`with`,
/// else the synthesizer, else the judge, else the first participant)
/// summarizes the whole conversation, and the new session — the same
/// participants, settings, judge, synthesizer and switches, titled
/// "<title> (continued)" — sends that summary before its first message
/// (`summary: {through: 0, from: id, …}`). Returns the new session.
pub async fn new_session_from_summary<F: FnMut(SessionEvent)>(
    id: &str,
    with: Option<&Value>,
    on_event: F,
) -> Result<Value, HostError> {
    let s = read_session(id)?;
    let n = s["turns"].as_array().map_or(0, Vec::len);
    if n == 0 {
        return Err(HostError::Invalid(
            "this session has no turns to summarize".into(),
        ));
    }
    let p = summarizer(&s, with)?;
    let mut summary = summarize(&s, n, &p, on_event).await?;
    summary["through"] = Value::from(0);
    summary["from"] = Value::from(id);
    let keep = |p: &Value| {
        let mut o = json!({
            "provider": p["provider"],
            "key": p["key"],
            "model": p["model"],
            "settings": p["settings"],
        });
        if p["tools"].is_array() {
            o["tools"] = p["tools"].clone();
        }
        o
    };
    let title = s["title"].as_str().unwrap_or("").trim();
    let mut spec = json!({
        "title": if title.is_empty() { String::new() } else { format!("{title} (continued)") },
        "system": s["system"],
        "participants": s["participants"].as_array().into_iter().flatten().map(keep).collect::<Vec<_>>(),
        "auto_judge": s["auto_judge"],
        "auto_synthesize": s["auto_synthesize"],
        "keep": s["keep"],
        "tools": s["tools"],
    });
    if s["workspace"].is_object() {
        // The folder and access; agents that write get new worktrees.
        spec["workspace"] = json!({
            "path": s["workspace"]["path"],
            "access": s["workspace"]["access"],
        });
    }
    for k in ["judge", "synthesizer"] {
        if s[k].is_object() {
            spec[k] = keep(&s[k]);
        }
    }
    let mut new = create_session(&spec)?;
    new["summary"] = summary;
    write_session(&new)?;
    Ok(with_retention(new))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_percents() {
        let size = |v: Value| parse_size(&v);
        assert_eq!(size(json!(1500)), Some(1500));
        assert_eq!(size(json!("1500")), Some(1500));
        assert_eq!(size(json!("500 MB")), Some(500_000_000));
        assert_eq!(size(json!("2gb")), Some(2_000_000_000));
        assert_eq!(size(json!("1.5 TB")), Some(1_500_000_000_000));
        assert_eq!(size(json!("10K")), Some(10_000));
        assert_eq!(size(json!("0")), Some(0));
        for bad in ["", "lots", "5 PB", "-1 GB", "GB"] {
            assert_eq!(size(json!(bad)), None, "{bad}");
        }
        let pct = |v: Value| parse_percent(&v);
        assert_eq!(pct(json!(80)), Some(80));
        assert_eq!(pct(json!("75%")), Some(75));
        assert_eq!(pct(json!(0)), None);
        assert_eq!(pct(json!(101)), None);
    }

    #[test]
    fn older_than_is_days_or_a_utc_date() {
        assert_eq!(cutoff("2026-11-01").unwrap(), "2026-11-01");
        assert_eq!(
            cutoff(" 2026-11-01T12:00:00Z ").unwrap(),
            "2026-11-01T12:00:00Z"
        );
        let d = cutoff("0d").unwrap();
        assert!(d.ends_with('Z') && d.len() == 20, "{d}");
        assert!(cutoff("30d").unwrap() < d);
        for bad in ["last week", "2026-1-01", "2026-11-01 12:00", "d", ""] {
            assert!(cutoff(bad).is_err(), "{bad}");
        }
        // Compared with `updated` as text: a date is that day's start.
        assert!("2026-10-31T23:59:59Z" < "2026-11-01");
        assert!("2026-11-01T00:00:00Z" >= "2026-11-01");
    }

    #[test]
    fn dates_are_utc() {
        assert_eq!(utc_iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc_iso(1_764_344_412), "2025-11-28T15:40:12Z");
        assert_eq!(utc_iso(951_782_400), "2000-02-29T00:00:00Z");
    }

    #[test]
    fn participants_are_written_provider_key_model() {
        let p = parse_participant("openai#work:gpt-4o").unwrap();
        assert_eq!(
            p,
            json!({ "provider": "openai", "key": "work", "model": "gpt-4o" })
        );
        let p = parse_participant("anthropic").unwrap();
        assert_eq!(
            p,
            json!({ "provider": "anthropic", "key": null, "model": null })
        );
        assert_eq!(
            participant_label(&json!({ "provider": "openai", "key": "work", "model": "gpt-4o" })),
            "openai#work · gpt-4o"
        );
    }

    fn turn(replies: Value, carried: Value) -> Value {
        json!({ "message": { "role": "user", "content": "Q" }, "replies": replies, "carried": carried })
    }

    #[test]
    fn the_carried_reply_is_chosen_else_own_else_any() {
        let replies = json!([
            { "participant": "p1", "status": "done", "text": "one" },
            { "participant": "p2", "status": "done", "text": "two" },
            { "participant": "p3", "status": "error" }
        ]);
        let t = turn(replies.clone(), Value::Null);
        assert_eq!(carried_text(&t, "p1").as_deref(), Some("one"));
        assert_eq!(carried_text(&t, "p2").as_deref(), Some("two"));
        // p3 failed: the first reply that finished.
        assert_eq!(carried_text(&t, "p3").as_deref(), Some("one"));
        // A chosen reply is everyone's.
        let t = turn(replies, json!({ "participant": "p2" }));
        assert_eq!(carried_text(&t, "p1").as_deref(), Some("two"));
        // Nothing finished: the turn is left out.
        let t = turn(
            json!([{ "participant": "p1", "status": "error" }]),
            Value::Null,
        );
        assert_eq!(carried_text(&t, "p1"), None);
    }

    #[test]
    fn the_synthesis_then_the_judges_pick_are_carried() {
        let replies = json!([
            { "participant": "p1", "status": "done", "text": "one" },
            { "participant": "p2", "status": "done", "text": "two" }
        ]);
        let mut t = turn(replies, Value::Null);
        t["judgement"] = json!({ "status": "done", "best": "p2" });
        assert_eq!(carried_text(&t, "p1").as_deref(), Some("two"));
        t["synthesis"] = json!({ "participant": "synthesis", "status": "done", "text": "both" });
        assert_eq!(carried_text(&t, "p1").as_deref(), Some("both"));
        assert_eq!(carried_reply(&t)["why"], "synthesis");
        t["carried"] = json!({ "participant": "p1" });
        assert_eq!(carried_text(&t, "p2").as_deref(), Some("one"));
    }

    #[test]
    fn a_verdict_is_read_from_the_judges_reply() {
        let labels = vec![
            ("A".to_string(), "p2".to_string()),
            ("B".to_string(), "p1".to_string()),
        ];
        let text = "Here you go:\n```json\n{\"ranking\": [\"B\", \"A\"], \"best\": \"B\", \"reasons\": {\"A\": \"thin\", \"B\": \"right\"}, \"scores\": {\"A\": 5, \"B\": 9}}\n```";
        let v = parse_judgement(text, &labels).unwrap();
        assert_eq!(v["best"], "p1");
        assert_eq!(v["ranking"], json!(["p1", "p2"]));
        assert_eq!(v["scores"], json!({ "p2": 5, "p1": 9 }));
        assert_eq!(v["reasons"]["p1"], "right");
        assert!(parse_judgement("no verdict", &labels).is_err());
        assert!(parse_judgement("{\"ranking\": []}", &labels).is_err());
    }

    #[test]
    fn a_participants_tools_override_the_sessions() {
        let s = json!({ "tools": ["web_search"] });
        assert_eq!(wanted_tools(&s, &json!({})), vec!["web_search"]);
        assert_eq!(
            wanted_tools(&s, &json!({ "tools": null })),
            vec!["web_search"]
        );
        assert!(wanted_tools(&s, &json!({ "tools": [] })).is_empty());
        assert_eq!(
            wanted_tools(&json!({}), &json!({ "tools": ["image_generation"] })),
            vec!["image_generation"]
        );
        assert!(
            tool_list(&json!(["web_search", "web_search"]))
                .unwrap()
                .len()
                == 1
        );
        assert!(tool_list(&json!("web_search")).is_err());
    }

    #[test]
    fn shuffles_are_permutations() {
        let mut v = shuffled(5);
        v.sort();
        assert_eq!(v, vec![0, 1, 2, 3, 4]);
        assert!(shuffled(0).is_empty());
    }

    #[test]
    fn the_thread_has_each_turn_and_its_carried_reply() {
        let s = json!({
            "system": "Be brief.",
            "turns": [
                turn(json!([{ "participant": "p1", "status": "done", "text": "A1" }]), Value::Null),
                turn(json!([{ "participant": "p1", "status": "error" }]), Value::Null)
            ]
        });
        let th = session_thread(&s, "p1", &json!({ "role": "user", "content": "Q3" }), false);
        assert_eq!(
            th,
            json!({ "system": "Be brief.", "messages": [
                { "role": "user", "content": "Q" },
                { "role": "assistant", "content": "A1" },
                { "role": "user", "content": "Q3" }
            ] })
        );
    }

    #[test]
    fn a_summary_and_pruning_change_what_is_sent() {
        let mut s = json!({
            "turns": [
                turn(json!([{ "participant": "p1", "status": "done", "text": "A1" }]), Value::Null),
                turn(json!([{ "participant": "p1", "status": "done", "text": "A2" }]), Value::Null),
                turn(json!([{ "participant": "p1", "status": "done", "text": "A3" }]), Value::Null)
            ]
        });
        let q = json!({ "role": "user", "content": "Q4" });
        assert_eq!(
            session_thread(&s, "p1", &q, false)["messages"]
                .as_array()
                .unwrap()
                .len(),
            7
        );
        // Turns 1–2 summarized: the summary leads turn 3's message.
        s["summary"] = json!({ "through": 2, "text": "They said hello." });
        let th = session_thread(&s, "p1", &q, false);
        let m = th["messages"].as_array().unwrap();
        assert_eq!(m.len(), 3);
        assert!(m[0]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("They said hello."));
        assert_eq!(m[0]["content"][1]["text"], "Q");
        assert_eq!(m[1]["content"], "A3");
        // Pruning past the summary leaves both out.
        s["pruned"] = json!(3);
        let th = session_thread(&s, "p1", &q, false);
        assert_eq!(th["messages"], json!([q]));
        // A summary of another session (through 0) leads the first message.
        let s = json!({ "turns": [], "summary": { "through": 0, "text": "Earlier: cats." } });
        let th = session_thread(&s, "p1", &q, false);
        assert!(th["messages"][0]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Earlier: cats."));
        assert_eq!(th["messages"][0]["content"][1]["text"], "Q4");
    }

    #[test]
    fn an_image_reply_is_carried_as_an_image_or_a_note() {
        let dir = tempfile::tempdir().unwrap();
        let img = dir.path().join("fox-1.png");
        std::fs::write(&img, b"PNG").unwrap();
        let reply = json!({ "participant": "p1", "status": "done", "text": "",
            "artifacts": [{ "path": img.display().to_string(), "type": "image", "media_type": "image/png", "revised_prompt": "a red fox" }] });
        let s = json!({ "turns": [turn(json!([reply]), Value::Null)] });
        let q = json!({ "role": "user", "content": "Make it blue" });
        // A model that doesn't take images gets a note.
        let th = session_thread(&s, "p1", &q, false);
        assert_eq!(th["messages"][1]["content"], "[image: a red fox]");
        assert_eq!(th["messages"][2], q);
        // One that does gets the image at the start of the next message.
        let th = session_thread(&s, "p1", &q, true);
        assert_eq!(
            th["messages"][1]["content"],
            "[image: a red fox] (attached to the next message)"
        );
        let next = &th["messages"][2]["content"];
        assert_eq!(next[0]["type"], "image");
        assert_eq!(next[0]["data"], "UE5H");
        assert_eq!(next[1]["text"], "Make it blue");
        // Its estimate counts the image.
        assert!(estimate_tokens(&th) >= 1600);
        // A file that's gone is left out.
        std::fs::remove_file(&img).unwrap();
        assert_eq!(
            session_thread(&s, "p1", &q, true)["messages"][1]["content"],
            ""
        );
    }

    #[test]
    fn image_replies_need_a_reviewer_that_takes_images() {
        let dir = tempfile::tempdir().unwrap();
        let img = dir.path().join("cat-1.png");
        std::fs::write(&img, b"PNG").unwrap();
        let s = json!({ "turns": [turn(json!([
            { "participant": "p1", "status": "done", "text": "",
              "artifacts": [{ "path": img.display().to_string(), "type": "image", "media_type": "image/png" }] },
            { "participant": "p2", "status": "done", "text": "a cat" }
        ]), Value::Null)] });
        let err = review_input(&s, 0, false, "the judge (j)")
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("doesn't take images"), "{err}");
        let (parts, labels) = review_input(&s, 0, true, "the judge (j)").unwrap();
        assert_eq!(labels.len(), 2);
        let c = parts.content();
        let a = c.as_array().unwrap();
        assert!(a.iter().any(|p| p["type"] == "image"));
        assert!(a
            .iter()
            .any(|p| p["text"].as_str().is_some_and(|t| t.contains("a cat"))));
    }

    #[test]
    fn estimates_are_four_characters_a_token() {
        let t = json!({ "system": "abcd", "messages": [{ "content": "abcdefgh" }, { "content": [{ "type": "text", "text": "ab" }, { "type": "image" }] }] });
        assert_eq!(estimate_tokens(&t), 4 + 1600);
    }
}
