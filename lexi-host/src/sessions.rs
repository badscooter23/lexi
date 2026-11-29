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
//! (§3.7).
//!
//! Stored as `sessions/<id>/session.json` in the Lexi home; files a reply
//! produces (images) go beside it. API keys are never stored, only a key's
//! name.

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

fn now_iso() -> String {
    utc_iso(now_secs())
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
    let providers = config::load_providers()?;
    if providers
        .pointer(&format!("/providers/{provider}"))
        .is_none()
    {
        return Err(HostError::UnknownProvider(provider));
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
/// key?, model?, settings?}…]}` (at least one). Returns the session.
pub fn new_session(spec: &Value) -> Result<Value, HostError> {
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
                s[k] = complete_participant(p, &[])?;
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
/// [label…]}`.
fn summary(s: &Value) -> Value {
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
    })
}

/// Every session's summary, the most recently used first.
pub fn list_sessions() -> Result<Vec<Value>, HostError> {
    let dir = sessions_dir();
    let mut out = Vec::new();
    if dir.exists() {
        for ent in std::fs::read_dir(&dir)? {
            let ent = ent?;
            let id = ent.file_name().to_string_lossy().to_string();
            if let Ok(s) = read_session(&id) {
                out.push(summary(&s));
            }
        }
    }
    out.sort_by(|a, b| {
        b["updated"]
            .as_str()
            .cmp(&a["updated"].as_str())
            .then(b["id"].as_str().cmp(&a["id"].as_str()))
    });
    Ok(out)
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
/// null}}` (null removes a setting, the judge or the synthesizer; a
/// participant's tools null follows the session's). Later turns use the changes;
/// earlier replies keep what they were sent with. Returns the session.
pub fn update_session(id: &str, patch: &Value) -> Result<Value, HostError> {
    let mut s = read_session(id)?;
    if let Some(t) = patch.get("title") {
        s["title"] = t.clone();
    }
    if let Some(sys) = patch.get("system") {
        s["system"] = sys.clone();
    }
    apply_review_settings(&mut s, patch)?;
    let find = |s: &Value, who: &str| -> Option<usize> {
        s["participants"]
            .as_array()?
            .iter()
            .position(|p| p["id"] == who || p["label"] == who)
    };
    for who in patch
        .get("remove")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let i = find(&s, who)
            .ok_or_else(|| HostError::Invalid(format!("no participant {who:?} in this session")))?;
        s["participants"].as_array_mut().unwrap().remove(i);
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
    s["updated"] = Value::from(now_iso());
    write_session(&s)?;
    Ok(s)
}

/// Delete a session and its files.
pub fn remove_session(id: &str) -> Result<(), HostError> {
    let dir = session_dir(id)?;
    if !dir.join("session.json").exists() {
        return Err(HostError::Invalid(format!("no session {id:?}")));
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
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

/// The text a turn carries into the thread for participant `pid`: the reply
/// you chose (or the synthesis), else the synthesis, else the judge's best,
/// else that participant's own, else the first that finished. None when no
/// reply finished (the turn is left out of the thread).
fn carried_text(turn: &Value, pid: &str) -> Option<String> {
    let text = |r: &Value| r["text"].as_str().unwrap_or("").to_string();
    let synthesis = (turn["synthesis"]["status"] == "done").then(|| text(&turn["synthesis"]));
    let chosen = turn["carried"]["participant"].as_str();
    if chosen == Some("synthesis") {
        if let Some(t) = synthesis.clone() {
            return Some(t);
        }
    }
    let replies = turn["replies"].as_array()?;
    let done = |r: &&Value| r["status"] == "done" && r["text"].is_string();
    if let Some(r) =
        chosen.and_then(|c| replies.iter().filter(done).find(|r| r["participant"] == c))
    {
        return Some(text(r));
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
        .map(text)
}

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
/// prompt, every earlier turn (your message and its carried reply), then
/// `message`. `{system?, messages}` (`lexi_core::lower_thread`).
pub fn session_thread(s: &Value, pid: &str, message: &Value) -> Value {
    let mut messages = Vec::new();
    for t in s["turns"].as_array().into_iter().flatten() {
        if let Some(text) = carried_text(t, pid) {
            messages.push(t["message"].clone());
            messages.push(json!({ "role": "assistant", "content": text }));
        }
    }
    messages.push(message.clone());
    let mut thread = json!({ "messages": messages });
    if let Some(sys) = s["system"].as_str().filter(|x| !x.trim().is_empty()) {
        thread["system"] = Value::from(sys);
    }
    thread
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
    on_event: &Mutex<F>,
) -> Value {
    let pid = p["id"].as_str().unwrap_or_default().to_string();
    let tools = wanted_tools(s, p);
    run_request(p, session_thread(s, &pid, message), &tools, files, on_event).await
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
    let eff = crate::models::resolve_model(&provider, model.as_deref(), None)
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
    let snapshot = s.clone();
    let futures = participants
        .iter()
        .map(|p| run_participant(&snapshot, p, &message, &files, &events));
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

/// What the judge and the synthesizer read for turn `i`: the conversation
/// before it (with its carried replies), its message, and its finished
/// replies labelled A, B, … in a shuffled order. Returns the text and the
/// labels (`label → participant`).
fn review_input(s: &Value, i: usize) -> Result<(String, Vec<(String, String)>), HostError> {
    let t = &s["turns"][i];
    let done: Vec<&Value> = t["replies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["status"] == "done" && r["text"].is_string())
        .collect();
    if done.len() < 2 {
        return Err(HostError::Invalid(format!(
            "turn {} needs at least two finished replies to compare",
            i + 1
        )));
    }
    let mut out = String::from("<conversation>\n");
    if let Some(sys) = s["system"].as_str().filter(|x| !x.trim().is_empty()) {
        out.push_str(&format!("System prompt: {sys}\n\n"));
    }
    for earlier in s["turns"].as_array().into_iter().flatten().take(i) {
        out.push_str(&format!("User: {}\n\n", message_text(&earlier["message"])));
        if let Some(a) = carried_text(earlier, "") {
            out.push_str(&format!("Assistant: {a}\n\n"));
        }
    }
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
        let cited = if sources.is_empty() {
            String::new()
        } else {
            format!("\nSources it cited:\n{}", sources.join("\n"))
        };
        out.push_str(&format!(
            "\n<answer label=\"{label}\">\n{}{cited}\n</answer>\n",
            r["text"].as_str().unwrap_or("")
        ));
        labels.push((label, r["participant"].as_str().unwrap_or("").to_string()));
    }
    Ok((out, labels))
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
    let (input, labels) = review_input(&s, i)?;
    let thread = json!({
        "system": review_template("judge"),
        "messages": [{ "role": "user", "content": input }],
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
    let (mut input, labels) = review_input(&s, i)?;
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
        "messages": [{ "role": "user", "content": input }],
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

#[cfg(test)]
mod tests {
    use super::*;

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
        let th = session_thread(&s, "p1", &json!({ "role": "user", "content": "Q3" }));
        assert_eq!(
            th,
            json!({ "system": "Be brief.", "messages": [
                { "role": "user", "content": "Q" },
                { "role": "assistant", "content": "A1" },
                { "role": "user", "content": "Q3" }
            ] })
        );
    }
}
