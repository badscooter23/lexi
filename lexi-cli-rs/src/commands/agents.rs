//! `agents` — coding agents (`docs/agent-abstraction.md`): configure them
//! (`list`, `show`, `set`, `add`, `rm`, `drivers`) and give them tasks
//! (`run`, `tasks …`).

use serde_json::{json, Map, Value};

use crate::cli::{AgentFlags, AgentsCmd, ComparisonsCmd, TasksCmd};
use crate::output::{dim, scalar, table, Io, EXIT_FAILURE, EXIT_OK};

use lexi_host::agents::{self, AgentEvent};
use lexi_host::efforts;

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
            copy,
            yes,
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
            let trust = match ensure_trust(io, folder.as_deref(), yes, copy) {
                Ok(t) => t,
                Err(code) => return code,
            };
            let spec = json!({
                "agent": agent,
                "prompt": prompt,
                "folder": folder,
                "access": if copy { "copy" } else { "read" },
                "trust": trust,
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
            TasksCmd::Diff { id, turn } => match agents::task_diff(id.as_deref(), turn) {
                Ok(d) => {
                    let head = format!(
                        "{}'s changes{}",
                        scalar(d.get("agent")),
                        turn.map(|n| format!(" in turn {n}")).unwrap_or_default()
                    );
                    io.result(diff_text(&head, &d), d)
                }
                Err(e) => io.fail(e),
            },
            TasksCmd::Apply { id, turn, dry_run } => {
                match agents::apply_task(id.as_deref(), turn, dry_run) {
                    Ok(r) => {
                        let what = format!(
                            "{}'s changes through turn {} ({}: {})",
                            scalar(r.get("agent")),
                            scalar(r.get("turn")),
                            diffstat(&r),
                            r["paths"]
                                .as_array()
                                .map(|p| p
                                    .iter()
                                    .map(|x| scalar(Some(x)))
                                    .collect::<Vec<_>>()
                                    .join(", "))
                                .unwrap_or_default()
                        );
                        let human = if dry_run {
                            format!("{what} would apply cleanly to {}.", scalar(r.get("folder")))
                        } else {
                            format!(
                                "Applied {what} to {}: not committed.",
                                scalar(r.get("folder"))
                            )
                        };
                        io.result(human, r)
                    }
                    Err(e) => io.fail(e),
                }
            }
            TasksCmd::Rm {
                ids,
                older_than,
                dry_run,
            } => tasks_rm(io, &ids, older_than.as_deref(), dry_run),
        },
        AgentsCmd::Compare {
            agents: names,
            text,
            folder,
            copy,
            judge,
            yes,
            timeout,
        } => {
            let prompt = match prompt_of(io, &text) {
                Ok(p) => p,
                Err(code) => return code,
            };
            let trust = match ensure_trust(io, folder.as_deref(), yes, copy) {
                Ok(t) => t,
                Err(code) => return code,
            };
            let list: Vec<String> = names
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            let spec = json!({
                "agents": list,
                "prompt": prompt,
                "folder": folder,
                "access": if copy { "copy" } else { "read" },
                "trust": trust,
                "judge": judge,
            });
            timed(timeout, compare(io, spec)).await
        }
        AgentsCmd::Judge { id, judge } => {
            match agents::judge_comparison(id.as_deref(), judge.as_deref()).await {
                Ok(j) => {
                    let ok = j["status"] == "done";
                    let code = io.result(judgement_text(&j), j);
                    if ok {
                        code
                    } else {
                        EXIT_FAILURE
                    }
                }
                Err(e) => io.fail(e),
            }
        }
        AgentsCmd::Comparisons { cmd } => match cmd {
            ComparisonsCmd::List => match agents::list_comparisons() {
                Ok(list) => {
                    let rows = list
                        .iter()
                        .map(|c| {
                            vec![
                                scalar(c.get("id")),
                                c["agents"]
                                    .as_array()
                                    .map(|a| {
                                        a.iter()
                                            .map(|x| scalar(Some(x)))
                                            .collect::<Vec<_>>()
                                            .join(", ")
                                    })
                                    .unwrap_or_default(),
                                scalar(c.get("prompt")).chars().take(50).collect(),
                                c["best"].as_str().unwrap_or("—").to_string(),
                            ]
                        })
                        .collect();
                    io.result(
                        table(
                            "Comparisons",
                            &["Comparison", "Agents", "Prompt", "Best"],
                            rows,
                        ),
                        Value::Array(list),
                    )
                }
                Err(e) => io.fail(e),
            },
            ComparisonsCmd::Show { id } => {
                let id = match id {
                    Some(i) => i,
                    None => match agents::latest_comparison_id() {
                        Ok(Some(i)) => i,
                        Ok(None) => return io.fail("there's no comparison yet"),
                        Err(e) => return io.fail(e),
                    },
                };
                match agents::get_comparison(&id) {
                    Ok(c) => io.result(comparison_text(&c), c),
                    Err(e) => io.fail(e),
                }
            }
            ComparisonsCmd::Rm { ids } => match agents::remove_comparisons(&ids) {
                Ok(r) => {
                    let n = ids.len();
                    io.result(
                        format!(
                            "Deleted {n} comparison{} and {} task(s).",
                            if n == 1 { "" } else { "s" },
                            r["tasks"].as_array().map_or(0, Vec::len)
                        ),
                        r,
                    )
                }
                Err(e) => io.fail(e),
            },
        },
        AgentsCmd::Trust { path } => match agents::trust_folder(&path) {
            Ok(list) => io.result(
                format!(
                    "Agents may work in {}.",
                    list.last().cloned().unwrap_or(path)
                ),
                json!(list),
            ),
            Err(e) => io.fail(e),
        },
        AgentsCmd::Untrust { path } => match agents::untrust_folder(&path) {
            Ok(list) => io.result(format!("Agents may no longer work in {path}."), json!(list)),
            Err(e) => io.fail(e),
        },
        AgentsCmd::Trusted => match agents::trusted_folders() {
            Ok(list) => io.result(
                if list.is_empty() {
                    "No folders yet: agents are asked about each one first.".to_string()
                } else {
                    list.join("\n")
                },
                json!(list),
            ),
            Err(e) => io.fail(e),
        },
    }
}

/// Before a task in a folder of yours: whether to trust it now (asking,
/// once per folder). `Ok(true)`: trust it with this task.
pub(crate) fn ensure_trust(
    io: &mut Io<'_>,
    folder: Option<&str>,
    yes: bool,
    copy: bool,
) -> Result<bool, u8> {
    let Some(folder) = folder else {
        return Ok(false);
    };
    match agents::is_trusted(folder) {
        Ok(true) => return Ok(false),
        Ok(false) => {}
        Err(e) => return Err(io.fail(e)),
    }
    if yes {
        return Ok(true);
    }
    let question = format!(
        "Let agents work in {folder}? They {} — and send what they read to their own accounts. [y/N] ",
        if copy {
            "change a copy of it (a git worktree) and run commands there"
        } else {
            "read it and run read-only commands there"
        }
    );
    match ask(io, &question) {
        Some(true) => Ok(true),
        Some(false) => Err(io.fail(format!("Not allowed: agents won't work in {folder}."))),
        None => Err(io.fail(format!(
            "agents haven't been allowed to work in {folder} yet: pass --yes, or run lexi agents trust {folder}"
        ))),
    }
}

/// Ask a yes/no question (in the app's console, or on a terminal): None
/// when there's no one to ask.
pub(crate) fn ask(io: &mut Io<'_>, question: &str) -> Option<bool> {
    use std::io::IsTerminal;
    let answer = if io.input.is_some() {
        io.read_text(question).ok()
    } else if std::io::stdin().is_terminal() {
        let _ = write!(io.err, "{question}");
        let _ = io.err.flush();
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).ok().map(|_| line)
    } else {
        None
    };
    answer.map(|a| matches!(a.trim().to_ascii_lowercase().as_str(), "y" | "yes"))
}

/// `2 files, +41 −7`.
/// An action an agent was denied (`denied` in a turn: Claude Code's
/// `permission_denials`): its tool and what it was for.
pub(crate) fn denied_label(d: &Value) -> String {
    let i = &d["tool_input"];
    let what = [
        "file_path",
        "notebook_path",
        "path",
        "command",
        "pattern",
        "url",
    ]
    .iter()
    .find_map(|k| i[*k].as_str())
    .unwrap_or("");
    format!("{} {}", scalar(d.get("tool_name")), what)
        .trim()
        .to_string()
}

pub(crate) fn diffstat(d: &Value) -> String {
    let n = d["files"].as_u64().unwrap_or(0);
    format!(
        "{n} file{}, +{} −{}",
        if n == 1 { "" } else { "s" },
        d["insertions"].as_u64().unwrap_or(0),
        d["deletions"].as_u64().unwrap_or(0)
    )
}

/// A per-file diff (`task_diff`, `effort_diff`) for a terminal: `head`
/// with the totals, then each file's patch.
pub(crate) fn diff_text(head: &str, d: &Value) -> String {
    let files = d["files"].as_array().cloned().unwrap_or_default();
    let n = files.len();
    let mut out = format!(
        "{head}: {n} file{}, +{} −{}\n",
        if n == 1 { "" } else { "s" },
        d["insertions"].as_u64().unwrap_or(0),
        d["deletions"].as_u64().unwrap_or(0)
    );
    for f in &files {
        out.push('\n');
        out.push_str(f["patch"].as_str().unwrap_or_default());
        if f["cut"] == true {
            out.push_str("… (cut: the rest of this file's patch isn't shown)\n");
        }
    }
    out.trim_end().to_string()
}

/// Run a comparison: each agent's steps on stderr as they come (with its
/// name), then each one's answer, and the judgement.
async fn compare(io: &mut Io<'_>, spec: Value) -> u8 {
    let json_mode = io.json;
    let color = io.color;
    let result = {
        let err = &mut *io.err;
        let on_event = |name: &str, ev: AgentEvent| {
            if json_mode {
                return;
            }
            if let Some(l) = step_line(&ev) {
                let _ = writeln!(err, "{}", dim(&format!("› [{name}] {l}"), color));
            }
        };
        agents::compare_agents(&spec, on_event).await
    };
    match result {
        Ok(c) => {
            let ok = c["tasks"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|t| t["status"] == "done");
            let code = io.result(comparison_text(&c), c);
            if ok {
                code
            } else {
                EXIT_FAILURE
            }
        }
        Err(e) => io.fail(e),
    }
}

/// A comparison: each agent's answer and changes, then the judgement.
fn comparison_text(c: &Value) -> String {
    let mut out = Vec::new();
    for e in c["tasks"].as_array().into_iter().flatten() {
        let agent = scalar(e.get("agent"));
        let Some(tid) = e["task"].as_str() else {
            out.push(format!("── {agent}: {}", scalar(e.get("error"))));
            continue;
        };
        let Ok(task) = agents::get_task(tid) else {
            out.push(format!("── {agent} (task {tid}, deleted)"));
            continue;
        };
        let last = task["turns"]
            .as_array()
            .and_then(|t| t.last())
            .cloned()
            .unwrap_or(Value::Null);
        out.push(format!("── {agent} · {}", turn_footer(&task, &last)));
        match last["error"].as_str() {
            Some(e) => out.push(format!("error: {e}")),
            None => out.push(scalar(last.get("text"))),
        }
        if last["diff"].is_object() {
            out.push(format!(
                "[changed {} in its copy (the diff: {}); lexi agents tasks apply {tid} puts them in your folder]",
                diffstat(&last["diff"]),
                scalar(last["diff"].get("path"))
            ));
        }
        for f in last["files"].as_array().into_iter().flatten() {
            out.push(format!(
                "[saved {}: {}]",
                scalar(f.get("type")),
                scalar(f.get("path"))
            ));
        }
        out.push(String::new());
    }
    if c["judgement"].is_object() {
        out.push(judgement_text(&c["judgement"]));
    }
    out.push(format!("comparison {}", scalar(c.get("id"))));
    out.join("\n")
}

/// The judge's verdict, agents by name.
fn judgement_text(j: &Value) -> String {
    if j["status"] != "done" {
        return format!("The judge couldn't judge: {}", scalar(j.get("error")));
    }
    let name = |t: &Value| {
        j["agents"][t.as_str().unwrap_or("")]
            .as_str()
            .unwrap_or("?")
            .to_string()
    };
    let mut lines = vec![format!(
        "Judged by {}: best {}",
        scalar(j.get("judge")),
        name(&j["best"])
    )];
    for (i, t) in j["ranking"].as_array().into_iter().flatten().enumerate() {
        let tid = t.as_str().unwrap_or("");
        lines.push(format!(
            "  {}. {} {}/10 — {}",
            i + 1,
            name(t),
            scalar(j["scores"].get(tid)),
            scalar(j["reasons"].get(tid))
        ));
    }
    lines.join("\n")
}

pub(crate) async fn timed<F: std::future::Future<Output = u8>>(timeout: Option<u64>, fut: F) -> u8 {
    match timeout {
        Some(secs) => lexi_host::with_request_timeout(secs, fut).await,
        None => fut.await,
    }
}

/// The prompt: the words, or stdin for `-`.
pub(crate) fn prompt_of(io: &mut Io<'_>, text: &[String]) -> Result<String, u8> {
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

/// The line a step or refusal prints as (others print nothing).
pub(crate) fn step_line(ev: &AgentEvent) -> Option<String> {
    match ev {
        AgentEvent::Step { label, .. } => Some(label.clone()),
        AgentEvent::Refused { label, reason } => Some(format!("Refused: {label} ({reason})")),
        _ => None,
    }
}

pub(crate) enum Turn {
    New(Value),
    Continue(Option<String>, String),
    /// One of an effort's attempts (`agent`'s): its first turn, another,
    /// or a round's.
    Effort {
        repo: String,
        name: Option<String>,
        agent: Option<String>,
        kind: EffortTurn,
    },
}

pub(crate) enum EffortTurn {
    Implement,
    Continue(String),
    Round(Value),
    Synthesize(Value),
}

/// Run a turn, its steps on stderr and its answer on stdout as they come;
/// then where its files are, and a line of stats. An effort's turn prints
/// the effort's line too, and `--json` gives the effort.
pub(crate) async fn run_turn(io: &mut Io<'_>, turn: Turn) -> u8 {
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
                other => {
                    if let Some(l) = step_line(&other) {
                        after_step = true;
                        if streamed {
                            let _ = writeln!(out);
                            streamed = false;
                        }
                        let _ = writeln!(err, "{}", dim(&format!("› {l}"), color));
                    }
                }
            }
        };
        match turn {
            Turn::New(spec) => agents::run_task(&spec, on_event).await.map(|t| (t, None)),
            Turn::Continue(id, prompt) => agents::continue_task(id.as_deref(), &prompt, on_event)
                .await
                .map(|t| (t, None)),
            Turn::Effort {
                repo,
                name,
                agent,
                kind,
            } => {
                let mut on_event = on_event;
                let one = |_: &str, ev: AgentEvent| on_event(ev);
                let e = match kind {
                    EffortTurn::Implement => efforts::implement(&repo, name.as_deref(), one).await,
                    EffortTurn::Continue(p) => {
                        efforts::continue_attempt(&repo, name.as_deref(), agent.as_deref(), &p, one)
                            .await
                    }
                    EffortTurn::Round(spec) => {
                        efforts::next_round(&repo, name.as_deref(), &spec, one).await
                    }
                    EffortTurn::Synthesize(spec) => {
                        efforts::synthesize(&repo, name.as_deref(), &spec, one).await
                    }
                };
                e.and_then(|e| {
                    let a = e["attempts"]
                        .as_array()
                        .and_then(|list| {
                            list.iter()
                                .rev()
                                .find(|a| agent.as_deref().is_some_and(|n| a["id"] == n))
                                .or_else(|| {
                                    list.iter()
                                        .rev()
                                        .find(|a| agent.as_deref().is_some_and(|n| a["agent"] == n))
                                })
                                .or(list.first())
                        })
                        .cloned()
                        .unwrap_or(Value::Null);
                    let t = agents::get_task(a["task"].as_str().unwrap_or_default())?;
                    Ok((t, Some((e, a))))
                })
            }
        }
    };
    let (task, effort) = match result {
        Ok(t) => t,
        Err(e) => return io.fail(e),
    };
    let last = task["turns"]
        .as_array()
        .and_then(|t| t.last())
        .cloned()
        .unwrap_or(Value::Null);
    if json_mode {
        io.json_line(effort.as_ref().map_or(&task, |(e, _)| e));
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
        if let Some((_, a)) = &effort {
            if last["diff"].is_object() {
                let _ = writeln!(
                    io.out,
                    "[committed {} on {}]",
                    diffstat(&last["diff"]),
                    scalar(a.get("branch"))
                );
            }
        } else if last["diff"].is_object() {
            let _ = writeln!(
                io.out,
                "[changed {} in its copy (the diff: {}); lexi agents tasks apply puts them in your folder]",
                diffstat(&last["diff"]),
                scalar(last["diff"].get("path"))
            );
        }
        for w in last["warnings"].as_array().into_iter().flatten() {
            let _ = writeln!(io.err, "warning: {}", scalar(Some(w)));
        }
        for d in last["denied"].as_array().into_iter().flatten() {
            let _ = writeln!(
                io.err,
                "denied: {} (the agent wasn't allowed to; nothing was asked)",
                denied_label(d)
            );
        }
        let _ = writeln!(io.err, "{}", dim(&turn_footer(&task, &last), color));
        if let Some((e, a)) = &effort {
            let _ = writeln!(
                io.err,
                "{}",
                dim(
                    &format!(
                        "effort {} · {} · {} commit(s), {} in all · next: lexi effort ship (or effort continue \"…\")",
                        scalar(e.get("name")),
                        scalar(a.get("branch")),
                        a["commits"].as_u64().unwrap_or(0),
                        diffstat(a)
                    ),
                    color
                )
            );
        }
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
