//! `agents` — coding agents (`docs/agent-abstraction.md`): configure them
//! (`list`, `show`, `set`, `add`, `rm`, `drivers`) and give them tasks
//! (`run`, `tasks …`).

use serde_json::{json, Map, Value};

use crate::cli::{AgentFlags, AgentsCmd, TasksCmd};
use crate::output::{dim, scalar, table, Io, EXIT_FAILURE, EXIT_OK};

use lexi_host::agents::{self, AgentEvent};

pub(crate) async fn run(io: &mut Io<'_>, cmd: AgentsCmd) -> u8 {
    match cmd {
        AgentsCmd::List => list(io).await,
        AgentsCmd::Show { name } => match agents::show_agent(&name).await {
            Ok(a) => io.result(agent_text(&a), a),
            Err(e) => io.fail(e),
        },
        AgentsCmd::Drivers => drivers(io),
        AgentsCmd::Set { name, flags } => match patch_of(&flags) {
            Ok(p) => match agents::set_agent(&name, &p) {
                Ok(a) => io.result(format!("Changed {name}.\n{}", agent_text(&a)), a),
                Err(e) => io.fail(e),
            },
            Err(e) => io.fail(e),
        },
        AgentsCmd::Add { name, flags } => {
            let Some(driver) = flags.driver.clone() else {
                return io.fail("give its driver: --driver NAME (lexi agents drivers lists them)");
            };
            let rest = AgentFlags {
                driver: None,
                ..flags
            };
            let bare = rest.command.is_none()
                && rest.model.is_none()
                && rest.billing.is_none()
                && rest.set.is_empty()
                && rest.unset.is_empty();
            let patch = if bare {
                Ok(Value::Null)
            } else {
                patch_of(&rest)
            };
            match patch {
                Ok(p) => match agents::add_agent(&name, &driver, &p) {
                    Ok(a) => io.result(format!("Added {name}.\n{}", agent_text(&a)), a),
                    Err(e) => io.fail(e),
                },
                Err(e) => io.fail(e),
            }
        }
        AgentsCmd::Rm { name } => match agents::remove_agent(&name) {
            Ok(r) => io.result(
                if r["reset"] == true {
                    format!("{name} is back to its defaults.")
                } else {
                    format!("Removed {name}.")
                },
                r,
            ),
            Err(e) => io.fail(e),
        },
        AgentsCmd::Run {
            agent,
            text,
            folder,
            model,
            key,
            set,
            system,
            timeout,
        } => {
            let prompt = match prompt_of(io, &text) {
                Ok(p) => p,
                Err(code) => return code,
            };
            let mut settings = Map::new();
            for raw in &set {
                match crate::coerce::parse_set_arg(raw) {
                    Ok((k, v)) => {
                        settings.insert(k, v);
                    }
                    Err(e) => return io.fail(e),
                }
            }
            let spec = json!({
                "agent": agent,
                "prompt": prompt,
                "folder": folder,
                "model": model,
                "key": key,
                "settings": settings,
                "system": system,
            });
            timed(timeout, run_turn(io, Turn::New(spec))).await
        }
        AgentsCmd::Tasks { cmd } => match cmd {
            TasksCmd::List => tasks_list(io),
            TasksCmd::Show { id } => tasks_show(io, id),
            TasksCmd::Continue {
                task,
                text,
                timeout,
            } => {
                let prompt = match prompt_of(io, &text) {
                    Ok(p) => p,
                    Err(code) => return code,
                };
                timed(timeout, run_turn(io, Turn::Continue(task, prompt))).await
            }
            TasksCmd::Rm {
                ids,
                older_than,
                dry_run,
            } => tasks_rm(io, &ids, older_than.as_deref(), dry_run),
        },
    }
}

async fn timed<F: std::future::Future<Output = u8>>(timeout: Option<u64>, fut: F) -> u8 {
    match timeout {
        Some(secs) => lexi_host::with_request_timeout(secs, fut).await,
        None => fut.await,
    }
}

/// The prompt: the words, or stdin for `-`.
fn prompt_of(io: &mut Io<'_>, text: &[String]) -> Result<String, u8> {
    let p = if text.len() == 1 && text[0] == "-" {
        io.read_text("Prompt: ")
            .map(|t| t.trim_end().to_string())
            .map_err(|e| io.fail(e))?
    } else {
        text.join(" ")
    };
    if p.trim().is_empty() {
        return Err(io.fail("give a prompt"));
    }
    Ok(p)
}

/// `agents set` / `add` flags as a patch.
fn patch_of(f: &AgentFlags) -> Result<Value, String> {
    let mut p = Map::new();
    if let Some(d) = &f.driver {
        p.insert("driver".into(), Value::from(d.as_str()));
    }
    if let Some(c) = &f.command {
        p.insert(
            "command".into(),
            if c.trim() == "none" {
                Value::Null
            } else {
                let parts =
                    shlex::split(c).ok_or_else(|| format!("couldn't read the command {c:?}"))?;
                json!(parts)
            },
        );
    }
    if let Some(m) = &f.model {
        p.insert(
            "model".into(),
            if m.trim() == "none" {
                Value::Null
            } else {
                Value::from(m.as_str())
            },
        );
    }
    if let Some(b) = &f.billing {
        p.insert("billing".into(), Value::from(b.as_str()));
    }
    if !f.set.is_empty() || !f.unset.is_empty() {
        let mut s = Map::new();
        for raw in &f.set {
            let (k, v) = crate::coerce::parse_set_arg(raw)?;
            s.insert(k, v);
        }
        for k in &f.unset {
            s.insert(k.clone(), Value::Null);
        }
        p.insert("settings".into(), Value::Object(s));
    }
    if p.is_empty() {
        return Err(
            "nothing to change: give --model, --billing, --set, --command or --driver".into(),
        );
    }
    Ok(Value::Object(p))
}

fn settings_text(s: &Value) -> String {
    s.as_object()
        .filter(|m| !m.is_empty())
        .map(|m| {
            m.iter()
                .map(|(k, v)| format!("{k}={}", scalar(Some(v))))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_else(|| "—".into())
}

fn installed_text(a: &Value) -> String {
    match a["installed"].as_bool() {
        Some(true) => scalar(a.get("version")),
        Some(false) => "not installed".into(),
        None => "—".into(),
    }
}

fn signed_in_text(a: &Value) -> String {
    match a["signed_in"].as_bool() {
        Some(true) => "yes".into(),
        Some(false) => match a["setup"]["signin"].as_str() {
            Some(cmd) => format!("no: run `{cmd}`"),
            None => "no".into(),
        },
        None => "—".into(),
    }
}

/// One agent, in a few lines.
fn agent_text(a: &Value) -> String {
    let mut lines = vec![
        format!(
            "{} ({}, driver {})",
            scalar(a.get("name")),
            scalar(a.get("title")),
            scalar(a.get("driver"))
        ),
        format!(
            "  command:   {}",
            a["command"]
                .as_array()
                .map(|c| c
                    .iter()
                    .map(|x| scalar(Some(x)))
                    .collect::<Vec<_>>()
                    .join(" "))
                .unwrap_or_default()
        ),
        format!(
            "  model:     {}",
            a["model"].as_str().unwrap_or("(the CLI's default)")
        ),
        format!("  billing:   {}", billing_text(a)),
        format!("  settings:  {}", settings_text(&a["settings"])),
    ];
    if a.get("installed").is_some() {
        lines.push(format!("  installed: {}", installed_text(a)));
        lines.push(format!("  signed in: {}", signed_in_text(a)));
    }
    lines.join("\n")
}

fn billing_text(a: &Value) -> String {
    match a["billing"].as_str() {
        Some("signin") | None => "its own sign-in".into(),
        Some(k) => format!("{k} (a Lexi key)"),
    }
}

async fn list(io: &mut Io<'_>) -> u8 {
    let list = match agents::list_agents().await {
        Ok(l) => l,
        Err(e) => return io.fail(e),
    };
    let rows = list
        .iter()
        .map(|a| {
            vec![
                scalar(a.get("name")),
                scalar(a.get("driver")),
                installed_text(a),
                signed_in_text(a),
                a["model"].as_str().unwrap_or("—").to_string(),
                billing_text(a),
            ]
        })
        .collect();
    let mut human = table(
        "Agents",
        &[
            "Agent",
            "Driver",
            "Installed",
            "Signed in",
            "Model",
            "Billed to",
        ],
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
    human.push_str("\nGive one a task: lexi agents run NAME \"…\" [--folder PATH]");
    io.result(human, Value::Array(list))
}

fn drivers(io: &mut Io<'_>) -> u8 {
    match agents::list_drivers() {
        Ok(list) => {
            let rows = list
                .iter()
                .map(|d| {
                    vec![
                        scalar(d.get("name")),
                        scalar(d.get("kind")),
                        scalar(d.get("description")),
                        d["keys"]
                            .as_object()
                            .map(|k| k.keys().cloned().collect::<Vec<_>>().join(", "))
                            .filter(|k| !k.is_empty())
                            .unwrap_or_else(|| "—".into()),
                    ]
                })
                .collect();
            io.result(
                table(
                    "Drivers",
                    &["Driver", "Kind", "What", "Bills keys of"],
                    rows,
                ),
                Value::Array(list),
            )
        }
        Err(e) => io.fail(e),
    }
}

enum Turn {
    New(Value),
    Continue(Option<String>, String),
}

/// Run a turn, its steps on stderr and its answer on stdout as they come;
/// then where its files are, and a line of stats.
async fn run_turn(io: &mut Io<'_>, turn: Turn) -> u8 {
    let json_mode = io.json;
    let color = io.color;
    let result = {
        let (out, err) = (&mut *io.out, &mut *io.err);
        let mut streamed = false;
        // After a step's line, the agent's next text starts a line of its
        // own: its leading blank lines are left out.
        let mut after_step = false;
        let on_event = |ev: AgentEvent| {
            if json_mode {
                return;
            }
            match ev {
                AgentEvent::Delta(t) => {
                    let t = if after_step {
                        t.trim_start_matches(['\n', '\r'])
                    } else {
                        t.as_str()
                    };
                    if t.is_empty() {
                        return;
                    }
                    after_step = false;
                    let _ = write!(out, "{t}");
                    let _ = out.flush();
                    streamed = true;
                }
                AgentEvent::Step(l) => {
                    after_step = true;
                    if streamed {
                        let _ = writeln!(out);
                        streamed = false;
                    }
                    let _ = writeln!(err, "{}", dim(&format!("› {l}"), color));
                }
            }
        };
        match turn {
            Turn::New(spec) => agents::run_task(&spec, on_event).await,
            Turn::Continue(id, prompt) => {
                agents::continue_task(id.as_deref(), &prompt, on_event).await
            }
        }
    };
    let task = match result {
        Ok(t) => t,
        Err(e) => return io.fail(e),
    };
    let last = task["turns"]
        .as_array()
        .and_then(|t| t.last())
        .cloned()
        .unwrap_or(Value::Null);
    if json_mode {
        io.json_line(&task);
    } else {
        let _ = writeln!(io.out);
        if let Some(e) = last["error"].as_str() {
            let _ = writeln!(io.err, "error: {e}");
        }
        for f in last["files"].as_array().into_iter().flatten() {
            let _ = writeln!(
                io.out,
                "[saved {}: {}]",
                scalar(f.get("type")),
                scalar(f.get("path"))
            );
        }
        for w in last["warnings"].as_array().into_iter().flatten() {
            let _ = writeln!(io.err, "warning: {}", scalar(Some(w)));
        }
        let _ = writeln!(io.err, "{}", dim(&turn_footer(&task, &last), color));
    }
    if last["status"] == "done" {
        EXIT_OK
    } else {
        EXIT_FAILURE
    }
}

/// `task 20261202-…-4f2a · turn 2 · 12.3 s · ~$0.08 · signin`.
fn turn_footer(task: &Value, t: &Value) -> String {
    let mut parts = vec![
        format!("task {}", scalar(task.get("id"))),
        format!("turn {}", scalar(t.get("n"))),
    ];
    if let Some(ms) = t["stats"]["total_ms"].as_f64() {
        parts.push(format!("{:.1} s", ms / 1000.0));
    }
    if let Some(n) = t["steps"].as_array().map(Vec::len).filter(|n| *n > 0) {
        parts.push(format!("{n} step{}", if n == 1 { "" } else { "s" }));
    }
    if let Some(c) = t["cost_usd"].as_f64() {
        parts.push(format!("~${c:.2}"));
    }
    parts.push(match t["billing"].as_str() {
        Some("signin") | None => "its sign-in".into(),
        Some(k) => format!("billed to {k}"),
    });
    parts.join(" · ")
}

fn tasks_list(io: &mut Io<'_>) -> u8 {
    match agents::list_tasks() {
        Ok(list) => {
            let rows = list
                .iter()
                .map(|t| {
                    vec![
                        scalar(t.get("id")),
                        scalar(t.get("agent")),
                        scalar(t.get("title")).chars().take(50).collect(),
                        scalar(t.get("turns")),
                        scalar(t.get("status")),
                        scalar(t.get("updated"))
                            .chars()
                            .take(16)
                            .collect::<String>()
                            .replace('T', " "),
                    ]
                })
                .collect();
            io.result(
                table(
                    "Tasks",
                    &["Task", "Agent", "Prompt", "Turns", "Last", "Used"],
                    rows,
                ),
                Value::Array(list),
            )
        }
        Err(e) => io.fail(e),
    }
}

fn tasks_show(io: &mut Io<'_>, id: Option<String>) -> u8 {
    let id = match id {
        Some(i) => i,
        None => match agents::latest_task_id() {
            Ok(Some(i)) => i,
            Ok(None) => return io.fail("there's no task yet"),
            Err(e) => return io.fail(e),
        },
    };
    match agents::get_task(&id) {
        Ok(t) => {
            let mut out = vec![format!(
                "{} · {} · {}",
                scalar(t.get("id")),
                scalar(t.get("agent")),
                match t["folder"]["kind"].as_str() {
                    Some("read") => format!("reads {}", scalar(t["folder"].get("path"))),
                    _ => format!("in its own folder ({})", scalar(t["folder"].get("path"))),
                }
            )];
            for turn in t["turns"].as_array().into_iter().flatten() {
                out.push(format!(
                    "\n── turn {} · {}",
                    scalar(turn.get("n")),
                    turn_footer(&t, turn)
                ));
                out.push(format!("› {}", scalar(turn.get("prompt"))));
                if let Some(steps) = turn["steps"].as_array().filter(|s| !s.is_empty()) {
                    out.push(format!(
                        "  steps: {}",
                        steps
                            .iter()
                            .map(|s| scalar(Some(s)))
                            .collect::<Vec<_>>()
                            .join("; ")
                    ));
                }
                match turn["error"].as_str() {
                    Some(e) => out.push(format!("error: {e}")),
                    None => out.push(scalar(turn.get("text"))),
                }
                for f in turn["files"].as_array().into_iter().flatten() {
                    out.push(format!(
                        "[saved {}: {}]",
                        scalar(f.get("type")),
                        scalar(f.get("path"))
                    ));
                }
            }
            io.result(out.join("\n"), t)
        }
        Err(e) => io.fail(e),
    }
}

fn tasks_rm(io: &mut Io<'_>, ids: &[String], older_than: Option<&str>, dry_run: bool) -> u8 {
    if ids.is_empty() && older_than.is_none() {
        return io.fail("name the tasks to delete, or give --older-than");
    }
    match agents::remove_tasks(ids, older_than, dry_run) {
        Ok(r) => {
            let n = r["removed"].as_array().map_or(0, Vec::len);
            let what = format!("{n} task{}", if n == 1 { "" } else { "s" });
            io.result(
                if dry_run {
                    format!("Would delete {what}.")
                } else {
                    format!("Deleted {what}.")
                },
                r,
            )
        }
        Err(e) => io.fail(e),
    }
}
