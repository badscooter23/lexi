//! Running coding agents (`docs/agent-design.md`): an agent provider's API
//! definition has `transport: process`, and one turn is one run of its CLI
//! in the session's workspace — the command line from
//! [`lexi_core::agent_invocation`], each output line read with
//! [`lexi_core::agent_events`]. The run's environment is Lexi's without the
//! variables the definition names (so the CLI uses its own sign-in, §6), it
//! may go no longer than the request time limit without printing anything,
//! and stopping it (dropping the future) ends its whole process group.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

use crate::{config, HostError};

/// What a run reports as it goes.
#[derive(Debug, Clone)]
pub(crate) enum AgentEvent {
    /// Live text.
    Delta(String),
    /// A tool call or command: "Read src/upload.rs".
    Step(String),
}

/// The agent API a provider runs: its name and definition, when every one
/// of its bindings is an agent (`transport: process`). The provider's own
/// `command` (another path to the CLI, a wrapper) replaces the
/// definition's.
pub(crate) fn agent_api(provider: &str) -> Option<(String, Value)> {
    let providers = config::load_providers().ok()?;
    let entry = providers.pointer(&format!("/providers/{provider}"))?;
    if !config::is_agent_entry(entry) {
        return None;
    }
    let api = lexi_core::provider_bindings(entry)
        .first()?
        .get("api")?
        .as_str()?
        .to_string();
    let mut def = config::load_api_def(&api).ok()?;
    if let Some(cmd) = entry.get("command").filter(|c| c.is_array()) {
        def["command"] = cmd.clone();
    }
    Some((api, def))
}

/// Ends a process group when dropped (a run that was stopped, timed out or
/// finished; ending an exited group does nothing).
struct GroupGuard(Option<u32>);

impl Drop for GroupGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.0 {
            // The child leads its own group (process_group(0)): -pid is it
            // and everything it started.
            unsafe {
                libc::kill(-(pid as i32), libc::SIGKILL);
            }
        }
        #[cfg(not(unix))]
        let _ = self.0;
    }
}

/// Run an agent once: `req` is `{message, workspace, access, model?,
/// agent_session?, system?, settings?, api_key?}` (see
/// `lexi_core::agent_invocation`; `api_key`: a Lexi key to bill, passed as
/// the definition's `env.key_as`).
/// Returns `{session_id?, text, error?, metadata, steps: [label…], request:
/// {argv, workdir}}` — `error` when the run failed (its text kept, if any).
/// `Err` only when it couldn't start.
pub(crate) async fn run_agent<F: FnMut(AgentEvent)>(
    def: &Value,
    req: &Value,
    mut on_event: F,
) -> Result<Value, HostError> {
    let inv = lexi_core::agent_invocation(def, req).map_err(HostError::Invalid)?;
    let argv: Vec<String> = inv["argv"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(String::from))
        .collect();
    let workdir = inv["workdir"].as_str().unwrap_or_default().to_string();
    if workdir.is_empty() || !Path::new(&workdir).is_dir() {
        return Err(HostError::Invalid(format!(
            "the agent's workspace {workdir:?} isn't a folder"
        )));
    }
    let program = argv.first().cloned().unwrap_or_default();
    let mut cmd = tokio::process::Command::new(&program);
    cmd.args(&argv[1..])
        .current_dir(&workdir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for v in inv["env_remove"].as_array().into_iter().flatten() {
        if let Some(v) = v.as_str() {
            cmd.env_remove(v);
        }
    }
    // A Lexi key the run bills instead of the CLI's sign-in (§6), as the
    // variable the definition names. It's never in the command line or the
    // reply.
    if let Some(key) = req.get("api_key").and_then(Value::as_str) {
        let Some(var) = def.pointer("/env/key_as").and_then(Value::as_str) else {
            return Err(HostError::Invalid(format!(
                "{} can't use a Lexi key: its definition names no variable to pass it in (env.key_as)",
                def.get("name").and_then(Value::as_str).unwrap_or("this agent")
            )));
        };
        cmd.env(var, key);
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
    if let Some(mut stdin) = child.stdin.take() {
        let text = inv["stdin"].as_str().unwrap_or_default().to_string();
        // A closed pipe (it exited at once) shows up as its error below.
        let _ = stdin.write_all(text.as_bytes()).await;
        drop(stdin);
    }
    // Standard error, kept short, for when it fails without saying why.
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
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| HostError::Invalid("no output from the agent".into()))?;
    let mut lines = BufReader::new(stdout).lines();
    let limit = config::request_timeout();
    let base = workdir.trim_end_matches(['/', '\\']).to_string();
    let prefixes = [format!("{base}/"), format!("{base}\\")];

    let mut session_id: Option<String> = None;
    let mut texts: Vec<String> = Vec::new();
    let mut steps: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut fin: Option<Value> = None;
    loop {
        let next = match limit {
            Some(d) => match tokio::time::timeout(d, lines.next_line()).await {
                Ok(r) => r,
                Err(_) => {
                    return Err(HostError::RequestTimeout(format!(
                        "the agent sent nothing for {} (request_timeout in config.json)",
                        secs_text(d)
                    )))
                }
            },
            None => lines.next_line().await,
        };
        let line = match next {
            Ok(Some(l)) => l,
            Ok(None) => break,
            Err(e) => {
                errors.push(format!("couldn't read the agent's output: {e}"));
                break;
            }
        };
        for ev in lexi_core::agent_events(def, &line) {
            match ev["kind"].as_str() {
                Some("session") => {
                    if let Some(id) = ev["id"].as_str() {
                        session_id = Some(id.to_string());
                    }
                }
                Some("delta") => {
                    if let Some(t) = ev["text"].as_str() {
                        on_event(AgentEvent::Delta(t.to_string()));
                    }
                }
                Some("text") => {
                    if let Some(t) = ev["text"].as_str() {
                        // A CLI that sends whole messages (no deltas): shown
                        // as they come, the last one the answer.
                        let sep = if texts.is_empty() { "" } else { "\n\n" };
                        on_event(AgentEvent::Delta(format!("{sep}{t}")));
                        texts.push(t.to_string());
                    }
                }
                Some("step") => {
                    if let Some(l) = ev["label"].as_str() {
                        let l =
                            short(&prefixes.iter().fold(l.to_string(), |l, p| l.replace(p, "")));
                        on_event(AgentEvent::Step(l.clone()));
                        steps.push(l);
                    }
                }
                Some("error") => {
                    if let Some(t) = ev["text"].as_str() {
                        errors.push(t.to_string());
                    }
                }
                Some("final") => fin = Some(ev),
                _ => {}
            }
        }
    }
    let status = child.wait().await.ok();
    let stderr_text = err_task.await.unwrap_or_default();
    let mut out = json!({
        "steps": steps,
        "request": { "argv": argv, "workdir": workdir },
        "metadata": {},
    });
    if let Some(id) = session_id {
        out["session_id"] = Value::from(id);
    }
    // The answer: the final event's text, else the last whole piece.
    let text = fin
        .as_ref()
        .and_then(|f| f["text"].as_str().map(String::from))
        .or_else(|| texts.last().cloned())
        .unwrap_or_default();
    out["text"] = Value::from(text);
    match fin {
        Some(f) => {
            out["metadata"] = f["metadata"].clone();
            if let Some(e) = f["error"].as_str() {
                out["error"] = Value::from(e);
            }
        }
        None => {
            let why = if !errors.is_empty() {
                errors.join("; ")
            } else if !stderr_text.trim().is_empty() {
                stderr_text.trim().to_string()
            } else {
                match status.and_then(|s| s.code()) {
                    Some(c) => format!("the agent exited (code {c}) without finishing"),
                    None => "the agent stopped without finishing".to_string(),
                }
            };
            out["error"] = Value::from(why);
        }
    }
    Ok(out)
}

/// A step's label for display: at most 120 characters.
fn short(label: &str) -> String {
    if label.chars().count() > 120 {
        let cut: String = label.chars().take(119).collect();
        format!("{cut}…")
    } else {
        label.to_string()
    }
}

/// `90 s` / `5 min`.
fn secs_text(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 120 && s.is_multiple_of(60) {
        format!("{} min", s / 60)
    } else {
        format!("{s} s")
    }
}

/// Run `argv` briefly (a version or sign-in check, never a paid call):
/// `Some(stdout)` when it ran and succeeded within 15 seconds.
async fn probe(argv: &[String], env_remove: &[String]) -> Option<String> {
    let (program, args) = argv.split_first()?;
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    for v in env_remove {
        cmd.env_remove(v);
    }
    let out = tokio::time::timeout(Duration::from_secs(15), cmd.output())
        .await
        .ok()?
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The coding agents Lexi can run (the shipped agent templates), whether
/// each is installed and signed in, and whether a provider uses it:
/// `[{name, title, installed, version?, signed_in?, providers: [name…],
/// models: [name…], settings: {name: {type, description}}, setup}]`. Runs each CLI's version and sign-in check (free, no model
/// call); nothing is changed.
pub async fn list_agents() -> Result<Vec<Value>, HostError> {
    let providers = config::load_providers().unwrap_or(Value::Null);
    let mut out = Vec::new();
    for name in config::template_names() {
        let t = config::provider_template(name)?;
        if !config::is_agent_entry(&t) {
            continue;
        }
        let def = lexi_core::provider_bindings(&t)
            .first()
            .and_then(|b| b.get("api").and_then(Value::as_str))
            .and_then(|a| config::load_api_def(a).ok())
            .unwrap_or(Value::Null);
        let env_remove: Vec<String> = def
            .pointer("/env/remove")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let argv = |k: &str| -> Vec<String> {
            t.pointer(&format!("/detect/{k}"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        };
        let version = probe(&argv("version"), &env_remove).await;
        let signed_in = match (&version, argv("signed_in")) {
            (Some(_), a) if !a.is_empty() => Some(probe(&a, &env_remove).await.is_some()),
            _ => None,
        };
        let users: Vec<String> = providers
            .get("providers")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(_, e)| {
                e.get("template").and_then(Value::as_str) == Some(name)
                    || (config::is_agent_entry(e)
                        && lexi_core::provider_bindings(e)
                            .iter()
                            .zip(lexi_core::provider_bindings(&t).iter())
                            .any(|(a, b)| a.get("api") == b.get("api")))
            })
            .map(|(k, _)| k.clone())
            .collect();
        out.push(json!({
            "name": name,
            "title": t.pointer("/setup/title").cloned().unwrap_or(Value::from(name)),
            "installed": version.is_some(),
            "version": version,
            "signed_in": signed_in,
            "providers": users,
            "models": t.get("model_choices").cloned().unwrap_or_else(|| json!([])),
            "settings": def.get("settings").cloned().unwrap_or_else(|| json!({})),
            "setup": t.get("setup").cloned().unwrap_or(Value::Null),
        }));
    }
    Ok(out)
}

/// Add the provider for a shipped coding agent (`claude-code`, `codex`), so
/// it can have keys of Lexi's (§6) and be set up before a session names it:
/// `{template: name}` in providers-config.yaml. Whether it was added (false:
/// it's there already).
pub fn add_agent(name: &str) -> Result<bool, HostError> {
    let is_agent = config::provider_template(name)
        .ok()
        .is_some_and(|t| config::is_agent_entry(&t));
    if !is_agent {
        let known: Vec<&str> = config::template_names()
            .into_iter()
            .filter(|n| {
                config::provider_template(n)
                    .ok()
                    .is_some_and(|t| config::is_agent_entry(&t))
            })
            .collect();
        return Err(HostError::Invalid(format!(
            "{name} isn't a coding agent Lexi can run (it can run: {})",
            known.join(", ")
        )));
    }
    ensure_agent_provider(name)
}

/// Add a provider for a shipped agent template (`claude-code`) when a
/// session names it and none exists yet: `{template: name}` in
/// providers-config.yaml. Whether it added one.
pub(crate) fn ensure_agent_provider(name: &str) -> Result<bool, HostError> {
    let providers = config::load_providers()?;
    if providers.pointer(&format!("/providers/{name}")).is_some() {
        return Ok(false);
    }
    let Ok(t) = config::provider_template(name) else {
        return Ok(false);
    };
    if !config::is_agent_entry(&t) {
        return Ok(false);
    }
    let mut entry = serde_json::Map::new();
    entry.insert("template".into(), Value::from(name));
    config::add_provider(name, &entry)?;
    Ok(true)
}
