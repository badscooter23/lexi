//! Chat sessions (`docs/session-design.md`): saved, multi-model
//! conversations. A session has participants (a provider and key, a model,
//! and that API's own settings) and turns; each turn goes to every
//! participant at once, and each reply keeps its stats. Every participant
//! sees one shared thread: for each earlier turn, the **carried reply** —
//! the one you chose, else (once judging and synthesis exist) theirs, else
//! the participant's own reply (§3.1).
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
    let s = json!({
        "version": SESSION_VERSION,
        "id": new_id(),
        "title": spec.get("title").and_then(Value::as_str).unwrap_or(""),
        "created": now,
        "updated": now,
        "system": spec.get("system").cloned().unwrap_or(Value::Null),
        "participants": participants,
        "turns": [],
    });
    write_session(&s)?;
    Ok(s)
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
/// value | null}}}` (null removes a setting). Later turns use the changes;
/// earlier replies keep what they were sent with. Returns the session.
pub fn update_session(id: &str, patch: &Value) -> Result<Value, HostError> {
    let mut s = read_session(id)?;
    if let Some(t) = patch.get("title") {
        s["title"] = t.clone();
    }
    if let Some(sys) = patch.get("system") {
        s["system"] = sys.clone();
    }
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
/// label, or `null` to clear the choice. What later turns are sent changes;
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
    s["updated"] = Value::from(now_iso());
    write_session(&s)?;
    Ok(s)
}

/// The text a turn carries into the thread for participant `pid`: the reply
/// you chose, else that participant's own, else the first that finished.
/// None when no reply finished (the turn is left out of the thread).
fn carried_text(turn: &Value, pid: &str) -> Option<String> {
    let replies = turn["replies"].as_array()?;
    let done = |r: &&Value| r["status"] == "done";
    let chosen = turn["carried"]["participant"].as_str();
    chosen
        .and_then(|c| replies.iter().filter(done).find(|r| r["participant"] == c))
        .or_else(|| {
            replies
                .iter()
                .filter(done)
                .find(|r| r["participant"] == pid)
        })
        .or_else(|| replies.iter().find(done))
        .map(|r| r["text"].as_str().unwrap_or("").to_string())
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
    /// A participant's reply finished (or failed): the reply as saved.
    Done { reply: Value },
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
    let req = crate::ChatRequest {
        prompt: json!({ "prompt": "" }),
        thread: Some(session_thread(s, &pid, message)),
        model: p["model"].as_str().map(String::from),
        set_paths: settings_paths(&p["settings"]),
        ..Default::default()
    };
    // Stream where the API can (for the time to the first token).
    let prepared = config::with_key_sync(key.clone(), || {
        crate::prepare_chat(&provider, &req, crate::ChatMode::Stream).or_else(|e| match e {
            HostError::Unsupported(_) => {
                crate::prepare_chat(&provider, &req, crate::ChatMode::Buffered)
            }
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
        crate::run_chat(&chat, |ev| {
            if let crate::StreamEvent::Delta(text) = ev {
                if let Ok(mut f) = first.lock() {
                    f.get_or_insert_with(Instant::now);
                }
                emit(SessionEvent::Delta {
                    participant: pid.clone(),
                    text: text.to_string(),
                });
            }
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
    Ok(turn)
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
