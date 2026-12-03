//! Running an agent CLI once (`docs/agent-abstraction.md` §6.2, `kind:
//! exec` drivers): the command line from [`lexi_core::agent_invocation`],
//! each output line read with [`lexi_core::agent_events`]. The run's
//! environment is Lexi's without the variables the driver names (so the CLI
//! uses its own sign-in, §5) plus a billing key when there is one; it may go
//! no longer than the request time limit without printing anything; and
//! stopping it (dropping the future) ends its whole process group.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

use crate::{config, HostError};

/// What a run reports as it goes.
#[derive(Debug, Clone)]
pub enum AgentEvent {
    /// A turn of task `task` starts (sent first, before anything runs).
    Started { task: String, turn: usize },
    /// Live text.
    Delta(String),
    /// A tool call or command: "Read src/upload.rs" — with its id and kind
    /// (`read`, `edit`, `execute`, …) when the agent gives them (ACP).
    Step {
        id: Option<String>,
        label: String,
        kind: Option<String>,
    },
    /// A step's status changed (`in_progress`, `completed`, `failed`).
    ToolStatus { id: String, status: String },
    /// Something the agent wasn't allowed to do, and why.
    Refused { label: String, reason: String },
    /// The agent's plan: `[{content, priority, status}]`.
    Plan(Value),
}

impl AgentEvent {
    /// A step with only a label.
    pub(crate) fn step(label: impl Into<String>) -> Self {
        AgentEvent::Step {
            id: None,
            label: label.into(),
            kind: None,
        }
    }

    /// The event as JSON, for a UI: `{event: started|delta|step|tool|refused|plan, …}`.
    pub fn to_value(&self) -> Value {
        match self {
            AgentEvent::Started { task, turn } => {
                json!({ "event": "started", "task": task, "turn": turn })
            }
            AgentEvent::Delta(t) => json!({ "event": "delta", "text": t }),
            AgentEvent::Step { id, label, kind } => {
                json!({ "event": "step", "id": id, "label": label, "kind": kind })
            }
            AgentEvent::ToolStatus { id, status } => {
                json!({ "event": "tool", "id": id, "status": status })
            }
            AgentEvent::Refused { label, reason } => {
                json!({ "event": "refused", "label": label, "reason": reason })
            }
            AgentEvent::Plan(entries) => json!({ "event": "plan", "entries": entries }),
        }
    }
}

/// Ends a process group when dropped (a run that was stopped, timed out or
/// finished; ending an exited group does nothing).
pub(super) struct GroupGuard(pub(super) Option<u32>);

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

/// Run an agent once: `req` is `{message, folder, access, model?, thread?,
/// system?, settings?}` (see `lexi_core::agent_invocation`); `key`, when
/// the run is billed to a Lexi key, is `(variable, value)`, set after the
/// driver's `env.remove` — it's never in the command line or the result.
/// Returns `{session_id?, text, error?, metadata, steps: [label…], request:
/// {argv, workdir}}` — `error` when the run failed (its text kept, if any).
/// `Err` only when it couldn't start.
pub(crate) async fn run_agent<F: FnMut(AgentEvent)>(
    def: &Value,
    req: &Value,
    key: Option<(&str, &str)>,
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
            "the agent's folder {workdir:?} isn't a folder"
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
                        on_event(AgentEvent::step(l.clone()));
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
pub(super) fn short(label: &str) -> String {
    if label.chars().count() > 120 {
        let cut: String = label.chars().take(119).collect();
        format!("{cut}…")
    } else {
        label.to_string()
    }
}

/// `90 s` / `5 min`.
pub(super) fn secs_text(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 120 && s.is_multiple_of(60) {
        format!("{} min", s / 60)
    } else {
        format!("{s} s")
    }
}

/// Run `argv` briefly (a version or sign-in check, never a paid call):
/// `Some(stdout)` when it ran and succeeded within 15 seconds.
pub(crate) async fn probe(argv: &[String], env_remove: &[String]) -> Option<String> {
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

/// Whether `program` can be run: a path that exists, or a name found on
/// the PATH (on Windows, also with the PATHEXT extensions).
pub(crate) fn on_path(program: &str) -> bool {
    if program.is_empty() {
        return false;
    }
    let p = Path::new(program);
    if p.components().count() > 1 {
        return p.is_file();
    }
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".into())
            .split(';')
            .map(|e| e.to_ascii_lowercase())
            .chain(std::iter::once(String::new()))
            .collect()
    } else {
        vec![String::new()]
    };
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|dir| {
            exts.iter()
                .any(|e| dir.join(format!("{program}{e}")).is_file())
        })
    })
}
