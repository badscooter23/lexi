//! `session` — chat sessions (`docs/session-design.md`): conversations
//! with several models at once, kept in the Lexi home.

use serde_json::{json, Map, Value};

use crate::cli::SessionCmd;
use crate::output::{scalar, table, Io, EXIT_FAILURE};

use lexi_host::sessions::{self, SessionEvent};

pub(crate) async fn run(io: &mut Io<'_>, cmd: SessionCmd) -> u8 {
    match cmd {
        SessionCmd::New {
            from: Some(from),
            summarizer,
            title,
            ..
        } => new_from(io, &from, summarizer.as_deref(), title).await,
        SessionCmd::New {
            with,
            title,
            system,
            set,
            judge,
            synthesizer,
            auto_judge,
            auto_synthesize,
            keep,
            tools,
            workspace,
            access,
            ..
        } => {
            let mut review = match review_patch(
                judge.as_deref(),
                synthesizer.as_deref(),
                auto_judge.then_some("on"),
                auto_synthesize.then_some("on"),
                keep.as_deref(),
            ) {
                Ok(r) => r,
                Err(e) => return io.fail(e),
            };
            if !tools.is_empty() {
                review.insert("tools".into(), json!(tool_names(&tools)));
            }
            if let Some(w) = workspace {
                review.insert(
                    "workspace".into(),
                    json!({ "path": w, "access": access.as_deref().unwrap_or("read") }),
                );
            }
            new(io, &with, title, system, &set, review)
        }
        SessionCmd::Judge { session, turn } => review(io, session, turn, false).await,
        SessionCmd::Synthesize { session, turn } => review(io, session, turn, true).await,
        SessionCmd::Send {
            session,
            prompt,
            text,
        } => send(io, session, prompt, &text).await,
        SessionCmd::List { sort } => list(io, &sort),
        SessionCmd::Limits {
            keep,
            max_size,
            keep_threshold,
            size_threshold,
        } => limits(io, keep, max_size, keep_threshold, size_threshold),
        SessionCmd::Pin { id } => pin(io, id, true),
        SessionCmd::Unpin { id } => pin(io, id, false),
        SessionCmd::Show { id, turn } => show(io, id, turn),
        SessionCmd::Edit {
            id,
            title,
            system,
            add,
            remove,
            set,
            unset,
            judge,
            synthesizer,
            auto_judge,
            auto_synthesize,
            keep,
            tools,
            participant_tools,
            workspace,
            access,
        } => {
            let mut review = match review_patch(
                judge.as_deref(),
                synthesizer.as_deref(),
                auto_judge.as_deref(),
                auto_synthesize.as_deref(),
                keep.as_deref(),
            ) {
                Ok(r) => r,
                Err(e) => return io.fail(e),
            };
            if !tools.is_empty() {
                review.insert("tools".into(), json!(tool_names(&tools)));
            }
            if !participant_tools.is_empty() {
                // Resolved against the session's participants in `edit`.
                review.insert("participant_tools".into(), json!(participant_tools));
            }
            match (workspace.as_deref(), access) {
                (Some("none"), _) => {
                    review.insert("workspace".into(), Value::Null);
                }
                (Some(w), access) => {
                    let mut ws = json!({ "path": w });
                    if let Some(a) = access {
                        ws["access"] = Value::from(a);
                    }
                    review.insert("workspace".into(), ws);
                }
                // The access alone: the folder stays.
                (None, Some(a)) => {
                    review.insert("workspace".into(), json!({ "access": a }));
                }
                (None, None) => {}
            }
            edit(io, id, title, system, &add, &remove, &set, &unset, review)
        }
        SessionCmd::Continue {
            session,
            turn,
            with,
        } => continue_with(io, session, turn, with.as_deref()),
        SessionCmd::Usage { id, message } => usage(io, id, message.as_deref()),
        SessionCmd::Compress {
            session,
            turns,
            with,
            clear,
        } => compress(io, session, turns, with.as_deref(), clear).await,
        SessionCmd::Prune { session, turns } => prune(io, session, turns),
        SessionCmd::Rm {
            ids,
            older_than,
            dry_run,
        } => rm(io, &ids, older_than.as_deref(), dry_run),
        SessionCmd::Apply {
            session,
            turn,
            with,
            dry_run,
        } => apply(io, session, turn, &with, dry_run),
    }
}

/// `session apply`: an agent's changes into the workspace.
fn apply(
    io: &mut Io<'_>,
    session: Option<String>,
    turn: Option<usize>,
    with: &str,
    dry_run: bool,
) -> u8 {
    let id = match which(session) {
        Ok(id) => id,
        Err(e) => return io.fail(e),
    };
    match sessions::apply_changes(&id, turn, with, dry_run) {
        Ok(r) => {
            let what = format!(
                "{}'s changes through turn {} ({})",
                scalar(r.get("label")),
                scalar(r.get("turn")),
                diffstat(&r)
            );
            let files: Vec<String> = r["paths"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|p| format!("  {}", p.as_str().unwrap_or("")))
                .collect();
            let msg = if dry_run {
                format!(
                    "{what} would apply cleanly to {}:\n{}",
                    scalar(r.get("workspace")),
                    files.join("\n")
                )
            } else {
                format!(
                    "Applied {what} to {} (not committed: review them with git diff):\n{}",
                    scalar(r.get("workspace")),
                    files.join("\n")
                )
            };
            io.result(msg, r)
        }
        Err(e) => io.fail(e),
    }
}

/// "3 files, +41 −7", from `{files, insertions, deletions}`.
fn diffstat(a: &Value) -> String {
    let n = a["files"].as_u64().unwrap_or(0);
    format!(
        "{n} file{}, +{} −{}",
        if n == 1 { "" } else { "s" },
        a["insertions"].as_u64().unwrap_or(0),
        a["deletions"].as_u64().unwrap_or(0)
    )
}

/// `12.3k` / `850`.
fn tokens_text(n: u64) -> String {
    if n >= 10_000 {
        format!("{}k", (n as f64 / 1000.0).round() as u64)
    } else if n >= 1000 {
        format!("{:.1}k", n as f64 / 1000.0)
    } else {
        n.to_string()
    }
}

/// "This session is near X's limit: about 165k of 200k tokens." — or None.
fn near_limit_text(u: &Value) -> Option<String> {
    if u["near"] != true {
        return None;
    }
    let w = &u["worst"];
    Some(format!(
        "this session is near {}'s limit: about {} of {} tokens. \
         `lexi session compress` summarizes the oldest turns, `lexi session prune --turns N` leaves them out, \
         `lexi session new --from ID` starts over from a summary",
        scalar(w.get("label")),
        tokens_text(w["tokens"].as_u64().unwrap_or(0)),
        tokens_text(w["window"].as_u64().unwrap_or(0)),
    ))
}

fn usage(io: &mut Io<'_>, id: Option<String>, message: Option<&str>) -> u8 {
    let id = match which(id) {
        Ok(id) => id,
        Err(e) => return io.fail(e),
    };
    let u = match sessions::session_usage(&id, message) {
        Ok(u) => u,
        Err(e) => return io.fail(e),
    };
    let rows = u["participants"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            vec![
                scalar(r.get("label")),
                tokens_text(r["tokens"].as_u64().unwrap_or(0)),
                r["window"]
                    .as_u64()
                    .map(tokens_text)
                    .unwrap_or_else(|| "?".into()),
                r["share"]
                    .as_f64()
                    .map(|s| format!("{:.0}%", s * 100.0))
                    .unwrap_or_else(|| "—".into()),
                match r["from"].as_str() {
                    Some("reported") => "reported".into(),
                    _ => "estimate".into(),
                },
            ]
        })
        .collect();
    let mut human = table(
        "Next request",
        &["Participant", "Tokens", "Window", "Used", "From"],
        rows,
    );
    if let Some(unknown) = u["unknown"].as_array().filter(|a| !a.is_empty()) {
        human.push_str(&format!(
            "\nNot counted (window unknown): {}. A configured model can say it: limits: {{context_window: N}}.",
            unknown.iter().map(|x| scalar(Some(x))).collect::<Vec<_>>().join(", ")
        ));
    }
    if let Some(t) = near_limit_text(&u) {
        human.push_str(&format!("\n{}{}.", t[..1].to_uppercase(), &t[1..]));
    }
    io.result(human, u)
}

async fn compress(
    io: &mut Io<'_>,
    session: Option<String>,
    turns: Option<usize>,
    with: Option<&str>,
    clear: bool,
) -> u8 {
    let id = match which(session) {
        Ok(id) => id,
        Err(e) => return io.fail(e),
    };
    if clear {
        return match sessions::update_session(&id, &json!({ "summary": null })) {
            Ok(s) => io.result(
                format!("Session {id} sends every turn it summarized again."),
                s,
            ),
            Err(e) => io.fail(e),
        };
    }
    let with = match with.map(sessions::parse_participant).transpose() {
        Ok(w) => w,
        Err(e) => return io.fail(e),
    };
    match sessions::compress_session(&id, turns, with.as_ref(), |_| {}).await {
        Ok(s) => {
            let sum = &s["summary"];
            let human = format!(
                "Summarized turns 1–{} of session {id} ({}); the summary is sent instead of them from now on:\n{}",
                scalar(sum.get("through")),
                scalar(sum.get("by")),
                scalar(sum.get("text"))
            );
            io.result(human, s)
        }
        Err(e) => io.fail(e),
    }
}

fn prune(io: &mut Io<'_>, session: Option<String>, turns: usize) -> u8 {
    let id = match which(session) {
        Ok(id) => id,
        Err(e) => return io.fail(e),
    };
    match sessions::prune_session(&id, turns) {
        Ok(s) => {
            let human = if turns == 0 {
                format!("Session {id} sends every turn again.")
            } else {
                format!(
                    "Session {id} leaves turn{} 1–{turns} out of what it sends (they stay in the transcript).",
                    if turns == 1 { "" } else { "s" }
                )
            };
            io.result(human, s)
        }
        Err(e) => io.fail(e),
    }
}

async fn new_from(
    io: &mut Io<'_>,
    from: &str,
    summarizer: Option<&str>,
    title: Option<String>,
) -> u8 {
    let with = match summarizer.map(sessions::parse_participant).transpose() {
        Ok(w) => w,
        Err(e) => return io.fail(e),
    };
    let s = match sessions::new_session_from_summary(from, with.as_ref(), |_| {}).await {
        Ok(s) => s,
        Err(e) => return io.fail(e),
    };
    removed_note(io, &s);
    let id = scalar(s.get("id"));
    let s = match title {
        Some(t) => match sessions::update_session(&id, &json!({ "title": t })) {
            Ok(s) => s,
            Err(e) => return io.fail(e),
        },
        None => s,
    };
    let human = format!(
        "Started session {id} with {}, from a summary of {from}:\n{}",
        participants_text(&s),
        scalar(s["summary"].get("text"))
    );
    io.result(human, s)
}

/// The session `id`, else the latest.
fn which(id: Option<String>) -> Result<String, String> {
    match id {
        Some(id) => Ok(id),
        None => sessions::latest_session_id()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| {
                "no sessions yet: start one with `lexi session new --with PROVIDER`".into()
            }),
    }
}

/// The participant `who` names: its id, its label, or a provider (when only
/// one participant uses it).
fn participant_id(participants: &[Value], who: &str) -> Result<String, String> {
    if let Some(p) = participants
        .iter()
        .find(|p| p["id"] == who || p["label"] == who)
    {
        return Ok(scalar(p.get("id")));
    }
    let by_provider: Vec<&Value> = participants
        .iter()
        .filter(|p| p["provider"] == who)
        .collect();
    match by_provider.as_slice() {
        [p] => Ok(scalar(p.get("id"))),
        [] => Err(format!(
            "no participant {who:?} (they are {})",
            participants
                .iter()
                .map(|p| format!("{} {}", scalar(p.get("id")), scalar(p.get("label"))))
                .collect::<Vec<_>>()
                .join(", ")
        )),
        _ => Err(format!(
            "{who:?} is several participants: use its id (p1, p2, …)"
        )),
    }
}

/// Tool names from `--tool` (comma lists too); `none` is no tools.
fn tool_names(raw: &[String]) -> Vec<String> {
    raw.iter()
        .flat_map(|t| t.split(','))
        .map(str::trim)
        .filter(|t| !t.is_empty() && *t != "none")
        .map(String::from)
        .collect()
}

/// The judge, synthesizer, auto switches and keep as a session patch.
fn review_patch(
    judge: Option<&str>,
    synthesizer: Option<&str>,
    auto_judge: Option<&str>,
    auto_synthesize: Option<&str>,
    keep: Option<&str>,
) -> Result<Map<String, Value>, String> {
    let mut out = Map::new();
    for (k, v) in [("judge", judge), ("synthesizer", synthesizer)] {
        match v {
            None => {}
            Some("none") | Some("") => {
                out.insert(k.into(), Value::Null);
            }
            Some(spec) => {
                out.insert(
                    k.into(),
                    sessions::parse_participant(spec).map_err(|e| e.to_string())?,
                );
            }
        }
    }
    for (k, v) in [
        ("auto_judge", auto_judge),
        ("auto_synthesize", auto_synthesize),
    ] {
        if let Some(v) = v {
            let on = match v {
                "on" | "true" | "yes" | "1" => true,
                "off" | "false" | "no" | "0" => false,
                other => {
                    return Err(format!(
                        "--{} is on or off, not {other:?}",
                        k.replace('_', "-")
                    ))
                }
            };
            out.insert(k.into(), Value::Bool(on));
        }
    }
    if let Some(k) = keep {
        out.insert("keep".into(), Value::from(k));
    }
    Ok(out)
}

/// `P:path=value` settings as `{participant id: {path: value}}`.
fn settings_patch(
    participants: &[Value],
    set: &[String],
    unset: &[String],
) -> Result<Value, String> {
    let mut out: Map<String, Value> = Map::new();
    for raw in set {
        let (who, rest) = raw
            .split_once(':')
            .ok_or_else(|| format!("--set is P:path=value, not {raw:?}"))?;
        let (path, v) = crate::coerce::parse_set_arg(rest)?;
        let id = participant_id(participants, who)?;
        out.entry(id).or_insert_with(|| json!({}))[path] = v;
    }
    for raw in unset {
        let (who, path) = raw
            .split_once(':')
            .ok_or_else(|| format!("--unset is P:path, not {raw:?}"))?;
        let id = participant_id(participants, who)?;
        out.entry(id).or_insert_with(|| json!({}))[path.to_string()] = Value::Null;
    }
    Ok(Value::Object(out))
}

fn new(
    io: &mut Io<'_>,
    with: &[String],
    title: Option<String>,
    system: Option<String>,
    set: &[String],
    review: Map<String, Value>,
) -> u8 {
    let mut participants = Vec::new();
    for spec in with {
        match sessions::parse_participant(spec) {
            Ok(p) => participants.push(p),
            Err(e) => return io.fail(e),
        }
    }
    let mut spec = json!({ "title": title, "system": system, "participants": participants });
    for (k, v) in review {
        spec[k] = v;
    }
    let s = match sessions::new_session(&spec) {
        Ok(s) => s,
        Err(e) => return io.fail(e),
    };
    removed_note(io, &s);
    let id = scalar(s.get("id"));
    let s = if set.is_empty() {
        s
    } else {
        let ps = s["participants"].as_array().cloned().unwrap_or_default();
        let patch = match settings_patch(&ps, set, &[]) {
            Ok(p) => p,
            Err(e) => {
                let _ = sessions::remove_session(&id);
                return io.fail(e);
            }
        };
        match sessions::update_session(&id, &json!({ "settings": patch })) {
            Ok(s) => s,
            Err(e) => {
                let _ = sessions::remove_session(&id);
                return io.fail(e);
            }
        }
    };
    let who = participants_text(&s);
    io.result(format!("Started session {id} with {who}."), s)
}

fn participants_text(s: &Value) -> String {
    let mut out = s["participants"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            let own = match p["tools"].as_array() {
                Some(t) if t.is_empty() => " [no tools]".to_string(),
                Some(t) => format!(
                    " [{}]",
                    t.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                None => String::new(),
            };
            format!("{} ({}){own}", scalar(p.get("label")), scalar(p.get("id")))
        })
        .collect::<Vec<_>>()
        .join(", ");
    let tools: Vec<&str> = s["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !tools.is_empty() {
        out.push_str(&format!("; tools: {}", tools.join(", ")));
    }
    if let Some(path) = s["workspace"]["path"].as_str() {
        out.push_str(&format!(
            "; agents work in {path} ({})",
            if s["workspace"]["access"] == "write" {
                "write: each in its own git worktree"
            } else {
                "read-only"
            }
        ));
    } else if s["participants"]
        .as_array()
        .is_some_and(|ps| ps.iter().any(|p| p["kind"] == "agent"))
    {
        out.push_str("; agents work in folders of their own (no project)");
    }
    out
}

/// Participant id → label, from the session's participants and its replies
/// (a participant since removed is still named).
fn labels_of(s: &Value) -> Map<String, Value> {
    let mut m = Map::new();
    for t in s["turns"].as_array().into_iter().flatten() {
        for r in t["replies"].as_array().into_iter().flatten() {
            if let Some(p) = r["participant"].as_str() {
                m.insert(p.to_string(), r["label"].clone());
            }
        }
    }
    for p in s["participants"].as_array().into_iter().flatten() {
        if let Some(id) = p["id"].as_str() {
            m.insert(id.to_string(), p["label"].clone());
        }
    }
    m
}

/// A judgement as lines: the judge and its stats, then each reply, best
/// first, with its score and reason (★ the best).
fn judgement_text(j: &Value, labels: &Map<String, Value>) -> String {
    let judge = scalar(j.get("judge"));
    if j["status"] != "done" {
        return format!(
            "── Judge · {judge}  failed\nerror: {}",
            scalar(j.get("error"))
        );
    }
    let mut lines = vec![format!("── Judge · {judge}  {}", stats_line(&j["stats"]))];
    for pid in j["ranking"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let star = if j["best"] == pid { "★" } else { " " };
        let label = labels
            .get(pid)
            .map(|l| scalar(Some(l)))
            .unwrap_or_else(|| pid.to_string());
        let score = j["scores"][pid]
            .as_u64()
            .map(|n| format!("  {n}/10"))
            .unwrap_or_default();
        let why = j["reasons"][pid]
            .as_str()
            .map(|w| format!(" — {w}"))
            .unwrap_or_default();
        lines.push(format!("{star} {pid} {label}{score}{why}"));
    }
    lines.join("\n")
}

/// A synthesis as a heading and its text.
fn synthesis_text(r: &Value) -> String {
    let by = scalar(r.get("by"));
    if r["status"] == "done" {
        format!(
            "── Synthesis · {by}  {}\n{}",
            stats_line(&r["stats"]),
            r["text"].as_str().unwrap_or("")
        )
    } else {
        format!(
            "── Synthesis · {by}  failed\nerror: {}",
            scalar(r.get("error"))
        )
    }
}

/// `session judge` / `session synthesize`: run one on a turn and print it.
async fn review(
    io: &mut Io<'_>,
    session: Option<String>,
    turn: Option<usize>,
    synthesize: bool,
) -> u8 {
    let id = match which(session) {
        Ok(id) => id,
        Err(e) => return io.fail(e),
    };
    let labels = sessions::get_session(&id)
        .map(|s| labels_of(&s))
        .unwrap_or_default();
    let r = if synthesize {
        sessions::synthesize_turn(&id, turn, |_| {}).await
    } else {
        sessions::judge_turn(&id, turn, |_| {}).await
    };
    match r {
        Ok(v) => {
            let human = if synthesize {
                synthesis_text(&v)
            } else {
                judgement_text(&v, &labels)
            };
            let failed = v["status"] != "done";
            let code = io.result(human, v);
            if failed {
                EXIT_FAILURE
            } else {
                code
            }
        }
        Err(e) => io.fail(e),
    }
}

/// `1.2 s to first token · 8.4 s · 640 tokens · 76 tok/s`.
pub(crate) fn stats_line(stats: &Value) -> String {
    let secs = |ms: &Value| format!("{:.1} s", ms.as_f64().unwrap_or(0.0) / 1000.0);
    let mut parts = Vec::new();
    if let Some(f) = stats.get("first_token_ms") {
        parts.push(format!("{} to first token", secs(f)));
    }
    if let Some(t) = stats.get("total_ms") {
        parts.push(secs(t));
    }
    if let Some(o) = stats.get("output_tokens") {
        parts.push(format!("{} tokens", scalar(Some(o))));
    }
    if let Some(r) = stats.get("tokens_per_sec") {
        parts.push(format!("{} tok/s", scalar(Some(r))));
    }
    parts.join(" · ")
}

fn reply_head(r: &Value) -> String {
    let stats = stats_line(&r["stats"]);
    let model = r["model"]
        .as_str()
        .filter(|m| !r["label"].as_str().unwrap_or("").contains(m));
    let who = match model {
        Some(m) => format!("{} · {m}", scalar(r.get("label"))),
        None => scalar(r.get("label")),
    };
    let mut stats = stats;
    if r["kind"] == "agent" {
        // A coding agent: how much it did, and its CLI's cost estimate.
        let n = r["steps"].as_array().map_or(0, Vec::len);
        stats.push_str(&format!(" · {n} step{}", if n == 1 { "" } else { "s" }));
        if let Some(c) = r["agent"]["cost_usd"].as_f64() {
            stats.push_str(&format!(" · ~${c:.2}"));
        }
    }
    if r["status"] == "done" {
        format!("── {who}  {stats}")
    } else {
        format!("── {who}  failed after {stats}")
    }
}

/// What an agent would have needed approval for (headless: denied).
fn denied_note(r: &Value) -> Option<String> {
    let d = r["denied"].as_array().filter(|d| !d.is_empty())?;
    let what: Vec<String> = d
        .iter()
        .map(|x| {
            x["tool_name"]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| scalar(Some(x)))
        })
        .collect();
    Some(format!(
        "[denied, since nobody could approve it: {}]",
        what.join(", ")
    ))
}

fn reply_body(r: &Value) -> String {
    let mut out = String::new();
    if r["status"] == "done" {
        out.push_str(r["text"].as_str().unwrap_or(""));
        let sources: Vec<&str> = r["sources"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if !sources.is_empty() {
            out.push_str(&format!("\nSources:\n  {}", sources.join("\n  ")));
        }
        if let Some(note) = denied_note(r) {
            out.push('\n');
            out.push_str(&note);
        }
        if let Some(m) = r["tools_missing"].as_array().filter(|m| !m.is_empty()) {
            let names: Vec<&str> = m.iter().filter_map(Value::as_str).collect();
            out.push_str(&format!(
                "\n[without {}: its API doesn't have it]",
                names.join(", ")
            ));
        }
        for a in r["artifacts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| a["type"] != "diff")
        {
            out.push_str(&format!(
                "\n[saved {}: {}]",
                scalar(a.get("type")),
                scalar(a.get("path"))
            ));
        }
    } else {
        out.push_str(&format!("error: {}", scalar(r.get("error"))));
    }
    if let Some(note) = changes_note(r) {
        out.push('\n');
        out.push_str(&note);
    }
    out
}

/// What an agent that writes changed this turn, in its own worktree.
fn changes_note(r: &Value) -> Option<String> {
    let a = r["artifacts"]
        .as_array()?
        .iter()
        .find(|a| a["type"] == "diff")?;
    Some(format!(
        "[changed {} in its own copy (the diff: {}); lexi session apply --with {} puts them in your folder]",
        diffstat(a),
        scalar(a.get("path")),
        scalar(r.get("participant"))
    ))
}

async fn send(
    io: &mut Io<'_>,
    session: Option<String>,
    prompt: Option<String>,
    text: &[String],
) -> u8 {
    let id = match which(session) {
        Ok(id) => id,
        Err(e) => return io.fail(e),
    };
    let text = match (prompt, text) {
        (Some(_), t) if !t.is_empty() => {
            return io.fail("give the message or --prompt NAME, not both")
        }
        (Some(name), _) => match lexi_host::config::resolve_prompt(Some(&name)) {
            Ok(p) => scalar(p.get("prompt")),
            Err(e) => return io.fail(e),
        },
        (None, t) if t.len() == 1 && t[0] == "-" => match io.read_text("Message: ") {
            Ok(t) => t.trim_end().to_string(),
            Err(e) => return io.fail(e),
        },
        (None, t) => t.join(" "),
    };
    if text.trim().is_empty() {
        return io.fail("give a message to send (or --prompt NAME)");
    }
    if let Some(t) = sessions::session_usage(&id, Some(&text))
        .ok()
        .and_then(|u| near_limit_text(&u))
    {
        io.warn(t);
    }
    let (single, labels, agents) = sessions::get_session(&id)
        .map(|s| {
            let agents: Vec<String> = s["participants"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|p| p["kind"] == "agent")
                .filter_map(|p| p["id"].as_str().map(String::from))
                .collect();
            (
                s["participants"].as_array().map_or(0, Vec::len) == 1,
                labels_of(&s),
                agents,
            )
        })
        .unwrap_or_default();
    let json_mode = io.json;
    let color = io.color;
    let result = {
        let (out, err) = (&mut *io.out, &mut *io.err);
        let mut streamed = false;
        let mut on_event = |ev: SessionEvent| {
            if json_mode {
                return;
            }
            match ev {
                SessionEvent::Judged { judgement, .. } => {
                    let _ = writeln!(out, "{}\n", judgement_text(&judgement, &labels));
                    let _ = out.flush();
                }
                SessionEvent::Synthesized { synthesis, .. } => {
                    let _ = writeln!(out, "{}\n", synthesis_text(&synthesis));
                    let _ = out.flush();
                }
                SessionEvent::Started { participant, .. }
                | SessionEvent::Delta { participant, .. }
                    if participant == "judge" || participant == "synthesis" => {}
                SessionEvent::Started { label, .. } if single => {
                    let _ = writeln!(err, "{}", crate::output::dim(&format!("── {label}"), color));
                }
                // A coding agent's steps, as it works (on stderr).
                SessionEvent::Activity { participant, label } if agents.contains(&participant) => {
                    let who = if single {
                        String::new()
                    } else {
                        format!("{participant} ")
                    };
                    let _ = writeln!(
                        err,
                        "{}",
                        crate::output::dim(&format!("  {who}› {label}"), color)
                    );
                }
                SessionEvent::Delta { text, .. } if single => {
                    let _ = write!(out, "{text}");
                    let _ = out.flush();
                    streamed = true;
                }
                SessionEvent::Done { reply } => {
                    if single && streamed {
                        let _ = writeln!(out);
                        let _ = writeln!(
                            err,
                            "{}",
                            crate::output::dim(&stats_line(&reply["stats"]), color)
                        );
                        if reply["status"] != "done" {
                            let _ = writeln!(out, "{}", reply_body(&reply));
                        } else if let Some(note) = denied_note(&reply) {
                            let _ = writeln!(out, "{note}");
                        }
                    } else {
                        let _ = writeln!(out, "{}", crate::output::dim(&reply_head(&reply), color));
                        let _ = writeln!(out, "{}\n", reply_body(&reply));
                    }
                    let _ = out.flush();
                }
                _ => {}
            }
        };
        sessions::send_turn(
            &id,
            &json!({ "role": "user", "content": text }),
            &mut on_event,
        )
        .await
    };
    match result {
        Ok(turn) => {
            let any_done = turn["replies"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|r| r["status"] == "done");
            if json_mode {
                io.json_line(&json!({ "session": id, "turn": turn }));
            }
            if any_done {
                crate::output::EXIT_OK
            } else {
                EXIT_FAILURE
            }
        }
        Err(e) => io.fail(e),
    }
}

/// `1.2 MB` / `850 KB` / `120 B`.
fn size_text(n: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if n < 1000 {
        return format!("{n} B");
    }
    let mut v = n as f64 / 1000.0;
    let mut u = 0;
    while v >= 1000.0 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if v < 10.0 {
        format!("{v:.1} {}", UNITS[u])
    } else {
        format!("{v:.0} {}", UNITS[u])
    }
}

fn list(io: &mut Io<'_>, sort: &str) -> u8 {
    let mut all = match sessions::list_sessions() {
        Ok(v) => v,
        Err(e) => return io.fail(e),
    };
    match sort {
        "recent" => {}
        "size" => all.sort_by_key(|s| std::cmp::Reverse(s["size"].as_u64().unwrap_or(0))),
        other => return io.fail(format_args!("--sort is recent or size, not {other:?}")),
    }
    let human = if all.is_empty() {
        "No sessions yet: start one with `lexi session new --with PROVIDER`.".to_string()
    } else {
        let rows = all
            .iter()
            .map(|s| {
                vec![
                    scalar(s.get("id")),
                    format!(
                        "{}{}",
                        if s["pinned"] == true { "📌 " } else { "" },
                        scalar(s.get("title"))
                    ),
                    scalar(s.get("updated"))
                        .replace('T', " ")
                        .chars()
                        .take(19)
                        .collect::<String>(),
                    scalar(s.get("turns")),
                    size_text(s["size"].as_u64().unwrap_or(0)),
                    s["participants"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|p| scalar(Some(p)))
                        .collect::<Vec<_>>()
                        .join(", "),
                ]
            })
            .collect();
        format!(
            "{}\n{}",
            table(
                "Sessions",
                &[
                    "Id",
                    "Title",
                    "Updated (UTC)",
                    "Turns",
                    "Size",
                    "Participants"
                ],
                rows,
            ),
            sessions::sessions_space()
                .map(|sp| space_line(&sp))
                .unwrap_or_default()
        )
    };
    io.result(human, Value::Array(all))
}

/// A share of a limit: `0.02%`, `4.5%`, `80%`.
fn percent_text(v: &Value) -> String {
    let p = v.as_f64().unwrap_or(0.0);
    if p > 0.0 && p < 0.01 {
        "<0.01%".to_string()
    } else if p < 1.0 && p > 0.0 {
        format!("{p:.2}%")
    } else if p < 10.0 && p.fract() != 0.0 {
        format!("{p:.1}%")
    } else {
        format!("{}%", p.round())
    }
}

/// `10 of 100 sessions (10%, +2 pinned) · 34 MB of 1.0 GB (3.4%).`, and
/// what to do when either is past its threshold.
fn space_line(sp: &Value) -> String {
    let n = |k: &str| sp[k].as_u64().unwrap_or(0);
    let pinned = if n("pinned") > 0 {
        format!(", +{} pinned", n("pinned"))
    } else {
        String::new()
    };
    let count = if n("keep") > 0 {
        format!(
            "{} of {} sessions ({}{pinned})",
            n("unpinned"),
            n("keep"),
            percent_text(&sp["keep_percent"])
        )
    } else if pinned.is_empty() {
        format!("{} sessions, no limit", n("count"))
    } else {
        format!("{} sessions ({} pinned), no limit", n("count"), n("pinned"))
    };
    let size = if n("max_size") > 0 {
        format!(
            "{} of {} ({})",
            size_text(n("size")),
            size_text(n("max_size")),
            percent_text(&sp["size_percent"])
        )
    } else {
        format!("{}, no limit", size_text(n("size")))
    };
    let mut line = format!("{count} · {size}.");
    if sp["near"] == true {
        line.push_str(&format!(
            " Near the limit{}: starting a session removes the oldest unpinned ones. Pin the ones to keep, see `lexi session rm --older-than 30d --dry-run`, or change the limits with `lexi session limits`.",
            match (sp["near_keep"] == true, sp["near_size"] == true) {
                (true, true) => " (sessions and space)",
                (true, false) => " (sessions)",
                _ => " (space)",
            }
        ));
    }
    line
}

fn limits(
    io: &mut Io<'_>,
    keep: Option<String>,
    max_size: Option<String>,
    keep_threshold: Option<String>,
    size_threshold: Option<String>,
) -> u8 {
    let mut patch = Map::new();
    for (k, v) in [
        ("keep", keep),
        ("max_size", max_size),
        ("keep_threshold", keep_threshold),
        ("size_threshold", size_threshold),
    ] {
        if let Some(v) = v {
            patch.insert(k.into(), Value::from(v));
        }
    }
    let changed = !patch.is_empty();
    let sp = match sessions::set_session_limits(&Value::Object(patch)) {
        Ok(sp) => sp,
        Err(e) => return io.fail(e),
    };
    let n = |k: &str| sp[k].as_u64().unwrap_or(0);
    let limit = |v: u64, text: String| if v == 0 { "no limit".to_string() } else { text };
    let rows = vec![
        vec![
            "Sessions (unpinned)".to_string(),
            if n("keep") > 0 {
                format!("{} ({})", n("unpinned"), percent_text(&sp["keep_percent"]))
            } else {
                n("unpinned").to_string()
            },
            limit(n("keep"), n("keep").to_string()),
            format!("{}%", n("keep_threshold")),
            if sp["near_keep"] == true { "near" } else { "" }.to_string(),
        ],
        vec![
            "Disk space (all)".to_string(),
            if n("max_size") > 0 {
                format!(
                    "{} ({})",
                    size_text(n("size")),
                    percent_text(&sp["size_percent"])
                )
            } else {
                size_text(n("size"))
            },
            limit(n("max_size"), size_text(n("max_size"))),
            format!("{}%", n("size_threshold")),
            if sp["near_size"] == true { "near" } else { "" }.to_string(),
        ],
    ];
    let mut human = table(
        "Session limits",
        &["", "Now", "Limit", "Tools at", ""],
        rows,
    );
    if n("pinned") > 0 {
        human.push_str(&format!(
            "\n{} pinned session{} (never removed; counted in the space).",
            n("pinned"),
            if n("pinned") == 1 { "" } else { "s" }
        ));
    }
    if changed {
        human.push_str(
            "\nSaved. Starting a session removes the oldest unpinned sessions past a limit.",
        );
    }
    io.result(human, sp)
}

/// Say which old sessions starting `s` removed (`removed_sessions`).
fn removed_note(io: &mut Io<'_>, s: &Value) {
    let Some(ids) = s["removed_sessions"].as_array().filter(|a| !a.is_empty()) else {
        return;
    };
    let n = ids.len();
    let limits = sessions::sessions_space()
        .map(|sp| {
            let n = |k: &str| sp[k].as_u64().unwrap_or(0);
            let mut l = Vec::new();
            if n("keep") > 0 {
                l.push(format!("the last {} sessions", n("keep")));
            }
            if n("max_size") > 0 {
                l.push(format!("{} in all", size_text(n("max_size"))));
            }
            l.join(", ")
        })
        .unwrap_or_default();
    io.warn(format_args!(
        "removed {n} old session{} to stay within {limits} ({}); pin a session to keep it, or change the limits with `lexi session limits`",
        if n == 1 { "" } else { "s" },
        ids.iter().map(|v| scalar(Some(v))).collect::<Vec<_>>().join(", ")
    ));
}

fn pin(io: &mut Io<'_>, id: Option<String>, on: bool) -> u8 {
    let id = match which(id) {
        Ok(id) => id,
        Err(e) => return io.fail(e),
    };
    match sessions::update_session(&id, &json!({ "pinned": on })) {
        Ok(s) => io.result(
            if on {
                format!("Pinned session {id}: it's kept until you delete it.")
            } else {
                format!("Unpinned session {id}.")
            },
            s,
        ),
        Err(e) => io.fail(e),
    }
}

fn show(io: &mut Io<'_>, id: Option<String>, turn: Option<usize>) -> u8 {
    let id = match which(id) {
        Ok(id) => id,
        Err(e) => return io.fail(e),
    };
    let s = match sessions::get_session(&id) {
        Ok(s) => s,
        Err(e) => return io.fail(e),
    };
    let turns = s["turns"].as_array().cloned().unwrap_or_default();
    let labels = labels_of(&s);
    if let Some(n) = turn {
        if n == 0 || n > turns.len() {
            return io.fail(format_args!("this session has {} turns", turns.len()));
        }
    }
    let mut lines = vec![format!(
        "Session {id} — {} ({} turn{})\nWith {}",
        if s["title"].as_str().unwrap_or("").is_empty() {
            "untitled".to_string()
        } else {
            format!("\"{}\"", scalar(s.get("title")))
        },
        turns.len(),
        if turns.len() == 1 { "" } else { "s" },
        participants_text(&s)
    )];
    if let Some(sys) = s["system"].as_str().filter(|x| !x.is_empty()) {
        lines.push(format!("System: {sys}"));
    }
    let pruned = s["pruned"].as_u64().unwrap_or(0) as usize;
    let through = s["summary"]["through"].as_u64().map(|n| n as usize);
    let summary_sent = through.is_some_and(|th| th >= pruned);
    if let Some(text) = s["summary"]["text"].as_str() {
        let what = match (through, s["summary"]["from"].as_str()) {
            (Some(0), Some(from)) => format!("a summary of session {from}"),
            (Some(th), _) => format!("a summary of turns 1–{th}"),
            _ => "a summary".into(),
        };
        let sent = if summary_sent { "" } else { " (not sent)" };
        lines.push(format!(
            "\n━━ Summary · {what}, by {}{sent}\n{text}",
            scalar(s["summary"].get("by"))
        ));
    }
    for t in &turns {
        let n = t["n"].as_u64().unwrap_or(0) as usize;
        if turn.is_some_and(|want| want != n) {
            continue;
        }
        let msg = lexi_core::message_ir::text_of(&lexi_core::message_from_dict(&t["message"]));
        let mark = if summary_sent && through.is_some_and(|th| n <= th) {
            "  (summarized)"
        } else if n <= pruned {
            "  (not sent)"
        } else {
            ""
        };
        lines.push(format!("\n━━ Turn {n} · you{mark}\n{msg}"));
        let carried = sessions::carried_reply(t);
        let chosen = carried["participant"].as_str();
        let why = match carried["why"].as_str() {
            Some("judge") => "  (carried: the judge's pick)",
            Some("chosen") => "  (carried)",
            _ => "",
        };
        for r in t["replies"].as_array().into_iter().flatten() {
            let mark = if chosen.is_some_and(|c| r["participant"] == c) {
                why
            } else {
                ""
            };
            if r["dropped"] == true {
                lines.push(format!("{}{mark}\n(not kept)", reply_head(r)));
            } else {
                lines.push(format!("{}{mark}\n{}", reply_head(r), reply_body(r)));
            }
        }
        if t["judgement"].is_object() {
            lines.push(judgement_text(&t["judgement"], &labels));
        }
        if t["synthesis"].is_object() {
            let mark = if chosen == Some("synthesis") {
                "  (carried)"
            } else {
                ""
            };
            lines.push(format!("{}{mark}", synthesis_text(&t["synthesis"])));
        }
    }
    let data = match turn {
        Some(n) => json!({ "id": id, "turn": turns[n - 1] }),
        None => s.clone(),
    };
    io.result(lines.join("\n"), data)
}

#[allow(clippy::too_many_arguments)]
fn edit(
    io: &mut Io<'_>,
    id: Option<String>,
    title: Option<String>,
    system: Option<String>,
    add: &[String],
    remove: &[String],
    set: &[String],
    unset: &[String],
    review: Map<String, Value>,
) -> u8 {
    let id = match which(id) {
        Ok(id) => id,
        Err(e) => return io.fail(e),
    };
    let s = match sessions::get_session(&id) {
        Ok(s) => s,
        Err(e) => return io.fail(e),
    };
    let ps = s["participants"].as_array().cloned().unwrap_or_default();
    let mut patch = Map::new();
    if let Some(t) = title {
        patch.insert("title".into(), Value::from(t));
    }
    if let Some(sys) = system {
        patch.insert(
            "system".into(),
            if sys.is_empty() {
                Value::Null
            } else {
                Value::from(sys)
            },
        );
    }
    let mut adds = Vec::new();
    for spec in add {
        match sessions::parse_participant(spec) {
            Ok(p) => adds.push(p),
            Err(e) => return io.fail(e),
        }
    }
    if !adds.is_empty() {
        patch.insert("add".into(), Value::Array(adds));
    }
    let mut removes = Vec::new();
    for who in remove {
        match participant_id(&ps, who) {
            Ok(id) => removes.push(Value::from(id)),
            Err(e) => return io.fail(e),
        }
    }
    if !removes.is_empty() {
        patch.insert("remove".into(), Value::Array(removes));
    }
    if !set.is_empty() || !unset.is_empty() {
        match settings_patch(&ps, set, unset) {
            Ok(p) => {
                patch.insert("settings".into(), p);
            }
            Err(e) => return io.fail(e),
        }
    }
    let mut review = review;
    // `P:NAMES` → {participant id: [names] | null}.
    if let Some(Value::Array(list)) = review.remove("participant_tools") {
        let mut out = Map::new();
        for raw in list.iter().filter_map(Value::as_str) {
            let Some((who, names)) = raw.split_once(':') else {
                return io.fail(format_args!("--participant-tools is P:NAMES, not {raw:?}"));
            };
            let id = match participant_id(&ps, who) {
                Ok(id) => id,
                Err(e) => return io.fail(e),
            };
            let v = match names.trim() {
                "session" => Value::Null,
                n => json!(tool_names(&[n.to_string()])),
            };
            out.insert(id, v);
        }
        patch.insert("participant_tools".into(), Value::Object(out));
    }
    patch.extend(review);
    if patch.is_empty() {
        return io.fail(
            "nothing to change: give --title, --system, --add, --remove, --set, --unset, \
             --judge, --synthesizer, --auto-judge, --auto-synthesize or --keep",
        );
    }
    match sessions::update_session(&id, &Value::Object(patch)) {
        Ok(s) => io.result(
            format!("Updated session {id}: with {}.", participants_text(&s)),
            s,
        ),
        Err(e) => io.fail(e),
    }
}

fn continue_with(io: &mut Io<'_>, session: Option<String>, turn: usize, with: Option<&str>) -> u8 {
    let id = match which(session) {
        Ok(id) => id,
        Err(e) => return io.fail(e),
    };
    let who = match (with, sessions::get_session(&id)) {
        (None, _) => None,
        (Some(w), Ok(s)) => {
            let ps = s["participants"].as_array().cloned().unwrap_or_default();
            // A participant since removed can still be named by its id or label.
            Some(participant_id(&ps, w).unwrap_or_else(|_| w.to_string()))
        }
        (Some(_), Err(e)) => return io.fail(e),
    };
    match sessions::choose_reply(&id, turn, who.as_deref()) {
        Ok(s) => {
            let msg = match &who {
                Some(w) => format!("Turn {turn} now carries {w}'s reply into the conversation."),
                None => format!("Turn {turn} carries each participant's own reply again."),
            };
            io.result(msg, s["turns"][turn - 1].clone())
        }
        Err(e) => io.fail(e),
    }
}

fn rm(io: &mut Io<'_>, ids: &[String], older_than: Option<&str>, dry_run: bool) -> u8 {
    let r = match sessions::remove_sessions(ids, older_than, dry_run) {
        Ok(r) => r,
        Err(e) => return io.fail(e),
    };
    let gone: Vec<String> = r["removed"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| scalar(Some(v)))
        .collect();
    let freed = size_text(r["freed"].as_u64().unwrap_or(0));
    let mut human = match (gone.len(), dry_run) {
        (0, _) => "No sessions to delete.".to_string(),
        (n, true) => format!(
            "Would delete {n} session{} ({freed}): {}.",
            if n == 1 { "" } else { "s" },
            gone.join(", ")
        ),
        (n, false) => format!(
            "Deleted {n} session{} ({freed}): {}.",
            if n == 1 { "" } else { "s" },
            gone.join(", ")
        ),
    };
    let pinned = r["kept_pinned"].as_array().map_or(0, Vec::len);
    if pinned > 0 {
        human.push_str(&format!(
            " Kept {pinned} pinned session{} that old.",
            if pinned == 1 { "" } else { "s" }
        ));
    }
    io.result(human, r)
}

/// `lexi agents`: the coding agents Lexi can run, installed or not.
pub(crate) async fn agents(io: &mut Io<'_>) -> u8 {
    let list = match lexi_host::agent::list_agents().await {
        Ok(l) => l,
        Err(e) => return io.fail(e),
    };
    let rows = list
        .iter()
        .map(|a| {
            vec![
                scalar(a.get("name")),
                if a["installed"] == true {
                    scalar(a.get("version"))
                } else {
                    "not installed".to_string()
                },
                match a["signed_in"].as_bool() {
                    Some(true) => "yes".to_string(),
                    Some(false) => match a["setup"]["signin"].as_str() {
                        Some(cmd) => format!("no: run `{cmd}`"),
                        None => "no: run its sign-in".to_string(),
                    },
                    None => "—".to_string(),
                },
                a["providers"]
                    .as_array()
                    .map(|p| {
                        p.iter()
                            .map(|x| scalar(Some(x)))
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| "(added when a session uses it)".to_string()),
            ]
        })
        .collect();
    let mut human = table(
        "Agents",
        &["Agent", "Installed", "Signed in", "Provider"],
        rows,
    );
    for a in &list {
        if a["installed"] != true || a["signed_in"] == false {
            let steps: Vec<String> = a["setup"]["steps"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|s| format!("  - {}", scalar(Some(s))))
                .collect();
            if !steps.is_empty() {
                human.push_str(&format!(
                    "\n{}:\n{}",
                    scalar(a.get("title")),
                    steps.join("\n")
                ));
            }
        }
    }
    let names: Vec<String> = list
        .iter()
        .map(|a| format!("--with {}", scalar(a.get("name"))))
        .collect();
    human.push_str(&format!(
        "\nUse them in a session: lexi session new {}  (add --workspace PATH for a project). Each uses its own sign-in; to bill one of Lexi's keys instead: lexi agents add NAME, lexi providers api-key set NAME#KEY, then --with NAME#KEY.",
        names.join(" ")
    ));
    io.result(human, Value::Array(list))
}

/// `lexi agents add NAME`: the agent's provider, so it can have keys.
pub(crate) fn add_agent(io: &mut Io<'_>, name: &str) -> u8 {
    match lexi_host::agent::add_agent(name) {
        Ok(added) => io.result(
            if added {
                format!("Added the {name} provider: it uses its own sign-in, or one of its keys when a session names it ({name}#KEY).")
            } else {
                format!("{name} is already a provider.")
            },
            json!({ "agent": name, "added": added }),
        ),
        Err(e) => io.fail(e),
    }
}
