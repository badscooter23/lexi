//! The ACP driver (`docs/agent-abstraction.md` §6.1): one turn is one run of
//! the agent's ACP command, spoken to in JSON-RPC 2.0 over its standard
//! input and output, a message per line — `initialize`, `session/new` (or
//! `session/resume` / `session/load` to go on with its thread), the mode and
//! model as config options, then `session/prompt`, reading `session/update`
//! notifications and answering the agent's own requests (permissions by
//! the task's access, `fs/*` inside its folder) until the prompt's answer.
//! The environment and the process group are handled as for exec drivers
//! (`run.rs`).

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde_json::{json, Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{ChildStdin, ChildStdout};

use super::run::{secs_text, short, GroupGuard};
use super::AgentEvent;
use crate::{config, HostError};

/// The ACP version Lexi speaks.
const PROTOCOL_VERSION: u64 = 1;

/// An error the agent answered a request with.
struct RpcError {
    code: i64,
    message: String,
}

/// One run's connection and what it has heard.
struct Run<F> {
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    next_id: u64,
    limit: Option<Duration>,
    folder: String,
    access: String,
    on_event: F,
    /// While a loaded session replays its history: heard, not shown.
    replaying: bool,
    /// Each tool call as last seen (its kind, title, locations).
    calls: HashMap<String, Value>,
    steps: Vec<String>,
    /// The agent's messages (text), the last one the answer.
    messages: Vec<String>,
    current: String,
    current_id: Option<String>,
    after_step: bool,
    denied: Vec<Value>,
    meta: Map<String, Value>,
}

impl<F: FnMut(AgentEvent)> Run<F> {
    async fn send(&mut self, msg: &Value) -> Result<(), HostError> {
        let mut line = msg.to_string();
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| HostError::Invalid(format!("couldn't write to the agent: {e}")))?;
        self.stdin
            .flush()
            .await
            .map_err(|e| HostError::Invalid(format!("couldn't write to the agent: {e}")))
    }

    /// The next message (lines that aren't JSON are skipped); None when its
    /// output ended.
    async fn read(&mut self) -> Result<Option<Value>, HostError> {
        loop {
            let next = match self.limit {
                Some(d) => match tokio::time::timeout(d, self.lines.next_line()).await {
                    Ok(r) => r,
                    Err(_) => {
                        return Err(HostError::RequestTimeout(format!(
                            "the agent sent nothing for {} (request_timeout in config.json)",
                            secs_text(d)
                        )))
                    }
                },
                None => self.lines.next_line().await,
            };
            match next {
                Ok(Some(l)) => {
                    if let Ok(v) = serde_json::from_str::<Value>(l.trim()) {
                        if v.is_object() {
                            return Ok(Some(v));
                        }
                    }
                }
                Ok(None) => return Ok(None),
                Err(e) => {
                    return Err(HostError::Invalid(format!(
                        "couldn't read the agent's output: {e}"
                    )))
                }
            }
        }
    }

    /// Send a request and wait for its answer, meanwhile answering the
    /// agent's requests and taking in its notifications. `Ok(Err(…))` is
    /// the agent's error answer; `Err` that the run itself broke (`None`:
    /// its output ended first).
    async fn call(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<Result<Value, RpcError>, Option<HostError>> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .await
            .map_err(Some)?;
        loop {
            let Some(msg) = self.read().await.map_err(Some)? else {
                return Err(None);
            };
            match (msg.get("method").and_then(Value::as_str), msg.get("id")) {
                (None, Some(i)) if i.as_u64() == Some(id) => {
                    if let Some(e) = msg.get("error") {
                        return Ok(Err(RpcError {
                            code: e["code"].as_i64().unwrap_or(0),
                            message: e["message"].as_str().unwrap_or("error").to_string(),
                        }));
                    }
                    return Ok(Ok(msg.get("result").cloned().unwrap_or(Value::Null)));
                }
                (Some(m), Some(i)) => {
                    let (m, i, p) = (m.to_string(), i.clone(), msg["params"].clone());
                    let answer = self.answer(&m, &p);
                    let reply = match answer {
                        Ok(result) => json!({ "jsonrpc": "2.0", "id": i, "result": result }),
                        Err((code, message)) => json!({
                            "jsonrpc": "2.0", "id": i, "error": { "code": code, "message": message }
                        }),
                    };
                    self.send(&reply).await.map_err(Some)?;
                }
                (Some("session/update"), None) => {
                    let u = msg["params"]["update"].clone();
                    self.update(&u);
                }
                _ => {}
            }
        }
    }

    /// Answer one of the agent's requests.
    fn answer(&mut self, method: &str, p: &Value) -> Result<Value, (i64, String)> {
        match method {
            "session/request_permission" => {
                let id = p["toolCall"]["toolCallId"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                let mut call = self.calls.get(&id).cloned().unwrap_or_else(|| json!({}));
                if let Some(o) = p["toolCall"].as_object() {
                    for (k, v) in o {
                        if !v.is_null() {
                            call[k] = v.clone();
                        }
                    }
                }
                let d = lexi_core::acp_permission(&json!({
                    "access": self.access,
                    "folder": self.folder,
                    "tool_call": call,
                    "options": p["options"],
                }));
                if d["allowed"] != true {
                    self.refused(&call, d["reason"].as_str().unwrap_or("not allowed"));
                }
                Ok(d["response"].clone())
            }
            "fs/read_text_file" => {
                let path = p["path"].as_str().unwrap_or_default();
                let text = std::fs::read_to_string(path)
                    .map_err(|e| (-32002, format!("couldn't read {path}: {e}")))?;
                let start = p["line"].as_u64().unwrap_or(1).max(1) as usize - 1;
                let content = match p["limit"].as_u64() {
                    Some(n) => text
                        .lines()
                        .skip(start)
                        .take(n as usize)
                        .collect::<Vec<_>>()
                        .join("\n"),
                    None if start > 0 => text.lines().skip(start).collect::<Vec<_>>().join("\n"),
                    None => text,
                };
                Ok(json!({ "content": content }))
            }
            "fs/write_text_file" => {
                let path = p["path"].as_str().unwrap_or_default().to_string();
                let call = json!({ "kind": "edit", "title": format!("Write {path}"), "locations": [{ "path": path }] });
                let d = lexi_core::acp_permission(&json!({
                    "access": self.access,
                    "folder": self.folder,
                    "tool_call": call,
                    "options": [{ "optionId": "yes", "kind": "allow_once" }],
                }));
                if d["allowed"] != true {
                    let why = d["reason"].as_str().unwrap_or("not allowed").to_string();
                    self.refused(&call, &why);
                    return Err((-32602, format!("not allowed: {why}")));
                }
                if let Some(parent) = Path::new(&path).parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                std::fs::write(&path, p["content"].as_str().unwrap_or_default())
                    .map_err(|e| (-32603, format!("couldn't write {path}: {e}")))?;
                Ok(json!({}))
            }
            other => Err((-32601, format!("Lexi doesn't offer {other}"))),
        }
    }

    /// Record (and show) something the agent wasn't allowed to do.
    fn refused(&mut self, call: &Value, why: &str) {
        let label = call["title"]
            .as_str()
            .filter(|t| !t.trim().is_empty())
            .map(String::from)
            .unwrap_or_else(|| call["kind"].as_str().unwrap_or("a tool").to_string());
        self.denied
            .push(json!({ "tool": label, "kind": call["kind"], "reason": why }));
        if !self.replaying {
            (self.on_event)(AgentEvent::Refused {
                label: short(&label),
                reason: why.to_string(),
            });
        }
    }

    /// Take in a `session/update`.
    fn update(&mut self, u: &Value) {
        if let Some(id) = u["toolCallId"].as_str() {
            let entry = self
                .calls
                .entry(id.to_string())
                .or_insert_with(|| json!({}));
            for k in ["kind", "title", "locations"] {
                if let Some(v) = u.get(k).filter(|v| !v.is_null()) {
                    entry[k] = v.clone();
                }
            }
        }
        if self.replaying {
            return;
        }
        for ev in lexi_core::acp_update(u, &self.folder) {
            match ev["kind"].as_str() {
                Some("delta") => {
                    let text = ev["text"].as_str().unwrap_or_default();
                    let msg = ev["message"].as_str().map(String::from);
                    let new_message = !self.current.is_empty()
                        && (self.after_step || (msg.is_some() && msg != self.current_id));
                    if new_message {
                        self.messages.push(std::mem::take(&mut self.current));
                        (self.on_event)(AgentEvent::Delta("\n\n".into()));
                    }
                    self.after_step = false;
                    self.current_id = msg;
                    self.current.push_str(text);
                    (self.on_event)(AgentEvent::Delta(text.to_string()));
                }
                Some("step") => {
                    let label = short(ev["label"].as_str().unwrap_or("tool"));
                    self.steps.push(label.clone());
                    self.after_step = true;
                    (self.on_event)(AgentEvent::Step {
                        id: ev["id"].as_str().map(String::from),
                        label,
                        kind: ev["tool_kind"].as_str().map(String::from),
                    });
                }
                Some("tool_status") => {
                    if let (Some(id), Some(st)) = (ev["id"].as_str(), ev["status"].as_str()) {
                        (self.on_event)(AgentEvent::ToolStatus {
                            id: id.to_string(),
                            status: st.to_string(),
                        });
                    }
                }
                Some("usage") => {
                    if let Some(c) = ev.get("cost_usd") {
                        self.meta.insert("cost_usd".into(), c.clone());
                    }
                    if let Some(n) = ev.get("used") {
                        self.meta.insert("context_used".into(), n.clone());
                    }
                }
                Some("plan") => {
                    self.meta.insert("plan".into(), ev["entries"].clone());
                    (self.on_event)(AgentEvent::Plan(ev["entries"].clone()));
                }
                _ => {}
            }
        }
    }

    /// Set a config option — by its id or its category (`mode`, `model`,
    /// `thought_level`) — to `value`, when the session has one that takes
    /// it. Whether it was set.
    async fn set_option(
        &mut self,
        session: &str,
        options: &mut Value,
        key: &str,
        value: &Value,
    ) -> Result<bool, HostError> {
        let Some(opt) = options
            .as_array()
            .into_iter()
            .flatten()
            .find(|o| o["id"] == key || o["category"] == key)
            .cloned()
        else {
            return Ok(false);
        };
        let takes = |vals: &Value| {
            vals.as_array().into_iter().flatten().any(|v| {
                v["value"] == *value
                    || v["options"]
                        .as_array()
                        .is_some_and(|g| g.iter().any(|x| x["value"] == *value))
            })
        };
        let ok = match opt["type"].as_str() {
            Some("boolean") => value.is_boolean(),
            _ => takes(&opt["options"]),
        };
        if !ok {
            return Ok(false);
        }
        let mut params = json!({ "sessionId": session, "configId": opt["id"], "value": value });
        if opt["type"] == "boolean" {
            params["type"] = Value::from("boolean");
        }
        match self.call("session/set_config_option", params).await {
            Ok(Ok(r)) => {
                if let Some(o) = r.get("configOptions").filter(|o| o.is_array()) {
                    *options = o.clone();
                }
                Ok(true)
            }
            Ok(Err(_)) => Ok(false),
            Err(e) => Err(e.unwrap_or_else(|| HostError::Invalid("the agent stopped".into()))),
        }
    }
}

/// Run one turn over ACP. `req` is as for exec drivers (`{message, folder,
/// access, model?, thread?, system?, settings?}`); `key` a billed key
/// (`(variable, value)`). Returns `{session_id, text, steps, error?,
/// metadata: {cost_usd?, stop_reason, denied?, plan?, context_used?},
/// request: {argv, workdir}, warnings}`; `Err` only when it couldn't start.
pub(crate) async fn run_acp<F: FnMut(AgentEvent)>(
    def: &Value,
    req: &Value,
    key: Option<(&str, &str)>,
    on_event: F,
) -> Result<Value, HostError> {
    let argv: Vec<String> = def["command"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(String::from))
        .collect();
    let workdir = req["folder"].as_str().unwrap_or_default().to_string();
    if workdir.is_empty() || !Path::new(&workdir).is_dir() {
        return Err(HostError::Invalid(format!(
            "the agent's folder {workdir:?} isn't a folder"
        )));
    }
    let name = def["title"]
        .as_str()
        .or(def["name"].as_str())
        .unwrap_or("the agent")
        .to_string();
    let program = argv.first().cloned().unwrap_or_default();
    let mut cmd = tokio::process::Command::new(&program);
    cmd.args(&argv[1..])
        .current_dir(&workdir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for v in def
        .pointer("/env/remove")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(v) = v.as_str() {
            cmd.env_remove(v);
        }
    }
    if let Some((var, value)) = key {
        cmd.env(var, value);
    }
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            HostError::Invalid(format!(
                "`{program}` isn't installed, or isn't on the PATH Lexi sees ({e})"
            ))
        } else {
            HostError::Invalid(format!("couldn't start `{program}`: {e}"))
        }
    })?;
    let _guard = GroupGuard(child.id());
    let stderr = child.stderr.take();
    let err_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(mut e) = stderr {
            let _ = e.read_to_end(&mut buf).await;
        }
        let text = String::from_utf8_lossy(&buf).to_string();
        let n = text.chars().count();
        if n > 4000 {
            text.chars().skip(n - 4000).collect()
        } else {
            text
        }
    });
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| HostError::Invalid("no input to the agent".into()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| HostError::Invalid("no output from the agent".into()))?;
    let mut run = Run {
        stdin,
        lines: BufReader::new(stdout).lines(),
        next_id: 0,
        limit: config::request_timeout(),
        folder: workdir.clone(),
        access: req["access"].as_str().unwrap_or("read").to_string(),
        on_event,
        replaying: false,
        calls: HashMap::new(),
        steps: Vec::new(),
        messages: Vec::new(),
        current: String::new(),
        current_id: None,
        after_step: false,
        denied: Vec::new(),
        meta: Map::new(),
    };
    let mut warnings: Vec<String> = Vec::new();
    let outcome = converse(&mut run, def, req, &name, &mut warnings).await;
    drop(run.stdin);
    let stderr_text = match tokio::time::timeout(Duration::from_secs(2), err_task).await {
        Ok(Ok(t)) => t,
        _ => String::new(),
    };
    if !run.current.is_empty() {
        run.messages.push(std::mem::take(&mut run.current));
    }
    let text = run.messages.last().cloned().unwrap_or_default();
    if !run.denied.is_empty() {
        run.meta
            .insert("denied".into(), Value::Array(run.denied.clone()));
    }
    let mut out = json!({
        "text": text,
        "steps": run.steps,
        "request": { "argv": argv, "workdir": workdir },
        "warnings": warnings,
    });
    match outcome {
        Ok((session, stop)) => {
            out["session_id"] = Value::from(session);
            run.meta
                .insert("stop_reason".into(), Value::from(stop.clone()));
            match stop.as_str() {
                "end_turn" => {}
                "cancelled" => out["error"] = Value::from("the agent stopped (cancelled)"),
                "refusal" => out["error"] = Value::from(format!("{name} refused")),
                other => out["error"] = Value::from(format!("{name} stopped: {other}")),
            }
        }
        Err((session, why)) => {
            if let Some(s) = session {
                out["session_id"] = Value::from(s);
            }
            let why = match why {
                Some(e) => e.to_string(),
                None if !stderr_text.trim().is_empty() => stderr_text.trim().to_string(),
                None => format!("{name} stopped without finishing"),
            };
            out["error"] = Value::from(why);
        }
    }
    out["metadata"] = Value::Object(run.meta);
    Ok(out)
}

/// The conversation of one turn: the session's id and the prompt's stop
/// reason, or what went wrong (the session's id if it got one; `None`: the
/// agent's output ended).
async fn converse<F: FnMut(AgentEvent)>(
    run: &mut Run<F>,
    def: &Value,
    req: &Value,
    name: &str,
    warnings: &mut Vec<String>,
) -> Result<(String, String), (Option<String>, Option<HostError>)> {
    let fail = |e: Option<HostError>| (None, e);
    let agent_error = |method: &str, e: RpcError| -> HostError {
        if e.code == -32000 {
            HostError::Invalid(format!(
                "{name} needs signing in{}",
                def["setup"]["signin"]
                    .as_str()
                    .map(|s| format!(": run `{s}` in a terminal"))
                    .unwrap_or_default()
            ))
        } else {
            HostError::Invalid(format!("{name} refused {method}: {}", e.message))
        }
    };
    let write = run.access != "read";
    let init = match run
        .call(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "clientCapabilities": {
                    "fs": { "readTextFile": true, "writeTextFile": write },
                    "terminal": false,
                },
                "clientInfo": { "name": "lexi", "title": "Lexi", "version": env!("CARGO_PKG_VERSION") },
            }),
        )
        .await
        .map_err(fail)?
    {
        Ok(r) => r,
        Err(e) => return Err(fail(Some(agent_error("initialize", e)))),
    };
    if init["protocolVersion"].as_u64() != Some(PROTOCOL_VERSION) {
        return Err(fail(Some(HostError::Invalid(format!(
            "{name} speaks ACP version {}, and Lexi speaks {PROTOCOL_VERSION}",
            init["protocolVersion"]
        )))));
    }
    let caps = &init["agentCapabilities"];
    let cwd = run.folder.clone();
    let system = req["system"].as_str().filter(|s| !s.trim().is_empty());
    let takes_system = caps["sessionCapabilities"].get("systemPrompt").is_some();
    // Its thread: resumed (no replay), else loaded (replayed, not shown),
    // else a new one.
    let thread = req["thread"].as_str().map(String::from);
    let mut how = "session/new";
    if let Some(t) = &thread {
        if caps["sessionCapabilities"].get("resume").is_some() {
            how = "session/resume";
        } else if caps["loadSession"] == true {
            how = "session/load";
        } else {
            warnings.push(format!(
                "{name} can't go on with its conversation: this turn starts a new one"
            ));
        }
        let _ = t;
    }
    let mut params = json!({ "cwd": cwd, "mcpServers": [] });
    if how != "session/new" {
        params["sessionId"] = Value::from(thread.clone().unwrap_or_default());
    } else if let (Some(s), true) = (system, takes_system) {
        params["systemPrompt"] = Value::from(s);
    }
    run.replaying = how == "session/load";
    let made = run.call(how, params).await.map_err(fail)?;
    run.replaying = false;
    let made = match made {
        Ok(r) => r,
        Err(e) => return Err(fail(Some(agent_error(how, e)))),
    };
    let session = match how {
        "session/new" => match made["sessionId"].as_str() {
            Some(s) => s.to_string(),
            None => {
                return Err(fail(Some(HostError::Invalid(format!(
                    "{name} started no session"
                )))))
            }
        },
        _ => thread.unwrap_or_default(),
    };
    let fail_in = |e: Option<HostError>| (Some(session.clone()), e);
    let mut options = made.get("configOptions").cloned().unwrap_or(Value::Null);
    // Its mode for the task's access (a config option, else the older modes).
    if let Some(mode) = def["modes"][run.access.as_str()].as_str() {
        let v = Value::from(mode);
        let set = run
            .set_option(&session, &mut options, "mode", &v)
            .await
            .map_err(|e| fail_in(Some(e)))?;
        let offered = made["modes"]["availableModes"]
            .as_array()
            .is_some_and(|m| m.iter().any(|x| x["id"] == mode));
        if !set && offered {
            match run
                .call(
                    "session/set_mode",
                    json!({ "sessionId": session, "modeId": mode }),
                )
                .await
                .map_err(fail_in)?
            {
                Ok(_) => {}
                Err(e) => {
                    warnings.push(format!("couldn't put {name} in {mode} mode: {}", e.message))
                }
            }
        } else if !set {
            warnings.push(format!(
                "{name} has no {mode} mode: its own permission requests still go to Lexi"
            ));
        }
    }
    if let Some(m) = req["model"].as_str() {
        if !run
            .set_option(&session, &mut options, "model", &Value::from(m))
            .await
            .map_err(|e| fail_in(Some(e)))?
        {
            warnings.push(format!("{name} didn't take the model {m}: it uses its own"));
        }
    }
    for (k, v) in req["settings"].as_object().cloned().unwrap_or_default() {
        match def["settings"][&k]["config"].as_str() {
            Some(c) => {
                if !run
                    .set_option(&session, &mut options, c, &v)
                    .await
                    .map_err(|e| fail_in(Some(e)))?
                {
                    warnings.push(format!("{name} didn't take {k}={v}"));
                }
            }
            None => warnings.push(format!("{k} has no ACP config option: left out")),
        }
    }
    let mut message = req["message"].as_str().unwrap_or_default().to_string();
    if let (Some(s), false) = (system, how == "session/new" && takes_system) {
        message = format!("[Instructions]\n{s}\n\n{message}");
    }
    let answer = run
        .call(
            "session/prompt",
            json!({ "sessionId": session, "prompt": [{ "type": "text", "text": message }] }),
        )
        .await
        .map_err(fail_in)?;
    match answer {
        Ok(r) => Ok((
            session,
            r["stopReason"].as_str().unwrap_or("end_turn").to_string(),
        )),
        Err(e) => Err(fail_in(Some(agent_error("the prompt", e)))),
    }
}
