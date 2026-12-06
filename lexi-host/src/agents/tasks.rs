//! Tasks (`docs/agent-abstraction.md` §7–8): one agent, a prompt and a
//! folder, run a turn at a time — the first with [`run_task`], more with
//! [`continue_task`], each resuming the agent's own conversation (its
//! thread). Kept in `agents/tasks/<id>/`: `task.json`, `files/` (what came
//! back) and `own/` (the folder of a task that has none of yours).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use serde_json::{json, Map, Value};

use super::{agent, agents_dir, check_settings, run, AgentEvent};
use crate::sessions::{cutoff, dir_size, new_id, now_iso};
use crate::{config, HostError};

/// How many tasks are kept (`agent_tasks_keep` in config.json; 0 keeps
/// them all): starting one removes the least recently used past it.
pub const DEFAULT_AGENT_TASKS_KEEP: u64 = 50;

/// What an agent is told the first time it works on an effort's attempt
/// (`docs/efforts-design.md` §4.4): `{branch}` is its branch.
const EFFORT_NOTE: &str = "[You're working in a git worktree of this repository, on the branch {branch}, for a change that will become one pull request. Commit as you like. Don't push, open or update pull requests, or switch branches: Lexi publishes the result, once it's been chosen.]";

/// What an agent is told the first time it runs in a task's own folder.
const OWN_FOLDER_NOTE: &str = "[Your current folder is empty and yours to work in. Any files you make for your answer (pictures as PNG, JPEG, GIF, WebP or SVG) go there: they're returned with your answer.]";

fn tasks_dir() -> PathBuf {
    agents_dir().join("tasks")
}

fn task_dir(id: &str) -> Result<PathBuf, HostError> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(HostError::Invalid(format!("invalid task id {id:?}")));
    }
    Ok(tasks_dir().join(id))
}

fn read_task(id: &str) -> Result<Value, HostError> {
    let path = task_dir(id)?.join("task.json");
    let text = std::fs::read_to_string(&path)
        .map_err(|_| HostError::Invalid(format!("no task {id:?}")))?;
    Ok(serde_json::from_str(&text)?)
}

fn write_task(t: &Value) -> Result<(), HostError> {
    let dir = task_dir(t["id"].as_str().unwrap_or_default())?;
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join("task.json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(t)?)?;
    std::fs::rename(&tmp, dir.join("task.json"))?;
    Ok(())
}

/// One run at a time per slot (`agents_parallel`), across this process.
fn slots() -> &'static tokio::sync::Semaphore {
    static SLOTS: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    SLOTS.get_or_init(|| tokio::sync::Semaphore::new(super::agents_parallel()))
}

/// Start a task and run its first turn. `spec` is `{agent, prompt, folder?
/// (a folder of yours it reads; none: an empty one of its own), model?,
/// key? (a provider key to bill instead of the agent's billing:
/// "anthropic#work"), settings?, system?}`. Returns the task: `{version,
/// id, agent, driver, title, created, updated, folder: {kind: own|read,
/// path}, model?, key?, settings, system?, turns: [turn]}` — a turn is
/// `{n, at, prompt, status: done|error, text, error?, steps, denied?, files,
/// thread, billing, model, cost_usd?, cost_total?, usage, stats, request:
/// {argv, workdir}, warnings?}`. A turn that fails is kept, with `error`.
pub async fn run_task<F: FnMut(AgentEvent)>(spec: &Value, on_event: F) -> Result<Value, HostError> {
    start_task(spec, None, on_event).await
}

/// Where an effort's attempt works (`lexi_host::efforts`): its worktree and
/// branch, made from `base` in `repo`.
pub(crate) struct EffortCopy {
    pub effort: String,
    pub round: u64,
    pub repo: PathBuf,
    pub base: String,
    pub worktree: PathBuf,
    pub branch: String,
}

/// [`run_task`], or an effort's attempt: a copy at the effort's worktree
/// and branch (the repository's trust was checked by the effort).
pub(crate) async fn start_task<F: FnMut(AgentEvent)>(
    spec: &Value,
    effort: Option<EffortCopy>,
    on_event: F,
) -> Result<Value, HostError> {
    let name = spec["agent"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| HostError::Invalid("a task needs an agent".into()))?;
    let prompt = spec["prompt"].as_str().unwrap_or_default();
    if prompt.trim().is_empty() {
        return Err(HostError::Invalid("a task needs a prompt".into()));
    }
    let (entry, d) = agent(name)?;
    let id = new_id();
    let folder = match (
        &effort,
        spec["folder"].as_str().filter(|s| !s.trim().is_empty()),
    ) {
        (Some(e), _) => json!({
            "kind": "copy",
            "path": e.repo.to_string_lossy(),
            "repo": e.repo.to_string_lossy(),
            "prefix": "",
            "base": e.base,
            "worktree": e.worktree.to_string_lossy(),
            "branch": e.branch,
        }),
        (None, Some(p)) => {
            let p = expand_home(p.trim());
            let real = real_path(&p)
                .map_err(|_| HostError::Invalid(format!("{} isn't a folder", p.display())))?;
            if !real.is_dir() {
                return Err(HostError::Invalid(format!(
                    "{} isn't a folder",
                    p.display()
                )));
            }
            // Your folder: agents work there only once you've said they may.
            if !super::path_trusted(&real) {
                if spec["trust"] == true {
                    super::trust_folder(&real.to_string_lossy())?;
                } else {
                    return Err(HostError::Invalid(format!(
                        "agents haven't been allowed to work in {} yet: trust it first (lexi agents trust PATH, or --yes)",
                        real.display()
                    )));
                }
            }
            match spec["access"].as_str().unwrap_or("read") {
                "read" => json!({ "kind": "read", "path": real.to_string_lossy() }),
                "copy" => {
                    let (repo, prefix, head) =
                        crate::git::repo_of(&real).map_err(HostError::Invalid)?;
                    json!({
                        "kind": "copy",
                        "path": real.to_string_lossy(),
                        "repo": repo.to_string_lossy(),
                        "prefix": prefix,
                        "base": head,
                        "worktree": task_dir(&id)?.join("work").to_string_lossy(),
                        "branch": format!("lexi/task/{id}"),
                    })
                }
                other => {
                    return Err(HostError::Invalid(format!(
                        "access is read or copy, not {other:?}"
                    )))
                }
            }
        }
        (None, None) => json!({
            "kind": "own",
            "path": task_dir(&id)?.join("own").to_string_lossy(),
        }),
    };
    if let Some(k) = spec["key"].as_str().filter(|s| !s.is_empty()) {
        // Checked now, so a mistake doesn't make a task.
        super::parse_billing(&Value::from(k), &d)?;
    }
    let settings = spec
        .get("settings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    check_settings(&d, &settings)?;
    let now = now_iso();
    let title: String = prompt
        .trim()
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(80)
        .collect();
    let mut task = json!({
        "version": 1,
        "id": id,
        "agent": name,
        "driver": entry["driver"],
        "title": title,
        "created": now,
        "updated": now,
        "folder": folder,
        "settings": settings,
        "turns": [],
    });
    for k in ["model", "key", "system"] {
        if let Some(v) = spec[k].as_str().filter(|s| !s.is_empty()) {
            task[k] = Value::from(v);
        }
    }
    if let Some(e) = &effort {
        task["effort"] = json!({ "name": e.effort, "round": e.round });
    }
    apply_retention(&id);
    run_turn(&mut task, prompt, on_event).await?;
    Ok(task)
}

/// Run another turn of task `id` (the latest when `None`): the agent
/// resumes its own conversation. Returns the task.
pub async fn continue_task<F: FnMut(AgentEvent)>(
    id: Option<&str>,
    prompt: &str,
    on_event: F,
) -> Result<Value, HostError> {
    if prompt.trim().is_empty() {
        return Err(HostError::Invalid("a turn needs a prompt".into()));
    }
    let id = match id {
        Some(i) => i.to_string(),
        None => {
            latest_task_id()?.ok_or_else(|| HostError::Invalid("there's no task yet".into()))?
        }
    };
    let mut task = read_task(&id)?;
    run_turn(&mut task, prompt, on_event).await?;
    Ok(task)
}

/// A folder's real path, as an agent reports it: symlinks resolved (macOS
/// `/private/var/…`), and on Windows without the `\\?\` prefix
/// `canonicalize` adds to a drive path (`C:\…`, which is what CLIs print).
pub(crate) fn real_path(p: &Path) -> std::io::Result<PathBuf> {
    let real = std::fs::canonicalize(p)?;
    #[cfg(windows)]
    {
        let s = real.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            if rest.as_bytes().get(1) == Some(&b':') {
                return Ok(PathBuf::from(rest));
            }
        }
    }
    Ok(real)
}

pub(crate) fn expand_home(p: &str) -> PathBuf {
    match p.strip_prefix("~/").or(p.strip_prefix("~\\")) {
        Some(rest) => dirs::home_dir().unwrap_or_default().join(rest),
        None if p == "~" => dirs::home_dir().unwrap_or_default(),
        None => PathBuf::from(p),
    }
}

/// The key a turn bills, as `(variable, value, "provider#key")`, or None
/// for the agent's own sign-in: the task's `key`, else the agent's
/// `billing`.
fn billing_key(
    task: &Value,
    entry: &Value,
    d: &Value,
) -> Result<Option<(String, String, String)>, HostError> {
    let b = match task["key"].as_str() {
        Some(k) => super::parse_billing(&Value::from(k), d)?,
        None => super::parse_billing(&entry["billing"], d)?,
    };
    let Some(text) = b.get("key").and_then(Value::as_str) else {
        return Ok(None);
    };
    let (provider, key) = config::split_key_arg(text, None)?;
    let var = d["keys"][&provider]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let providers = config::load_providers()?;
    let pentry = providers
        .pointer(&format!("/providers/{provider}"))
        .cloned()
        .ok_or_else(|| HostError::UnknownProvider(provider.clone()))?;
    let value = config::with_key_sync(key, || config::resolve_api_key(&provider, &pentry))?;
    Ok(Some((var, value, text.to_string())))
}

/// Run one turn of `task` with `prompt`, then save it.
async fn run_turn<F: FnMut(AgentEvent)>(
    task: &mut Value,
    prompt: &str,
    on_event: F,
) -> Result<(), HostError> {
    let on_event = Mutex::new(on_event);
    let emit = |ev: AgentEvent| {
        if let Ok(mut f) = on_event.lock() {
            f(ev);
        }
    };
    let name = task["agent"].as_str().unwrap_or_default().to_string();
    let (entry, mut d) = agent(&name)?;
    if let Some(cmd) = entry.get("command").filter(|c| c.is_array()) {
        d["command"] = cmd.clone();
    }
    let n = task["turns"].as_array().map_or(0, Vec::len) + 1;
    emit(AgentEvent::Started {
        task: task["id"].as_str().unwrap_or_default().to_string(),
        turn: n,
    });
    let kind = task["folder"]["kind"].as_str().unwrap_or("own").to_string();
    let own = kind == "own";
    let copy = kind == "copy";
    let folder = if copy {
        // Its worktree, made at the first turn from the commit your folder
        // was at; the folder inside it that matches yours.
        let wt = PathBuf::from(task["folder"]["worktree"].as_str().unwrap_or_default());
        if !wt.join(".git").exists() {
            let f = &task["folder"];
            crate::git::add_worktree(
                Path::new(f["repo"].as_str().unwrap_or_default()),
                &wt,
                f["branch"].as_str().unwrap_or_default(),
                f["base"].as_str().unwrap_or_default(),
            )
            .map_err(|e| HostError::Invalid(format!("couldn't make the task's copy: {e}")))?;
        }
        match task["folder"]["prefix"]
            .as_str()
            .map(|p| p.trim_end_matches('/'))
        {
            Some(p) if !p.is_empty() => wt.join(p),
            _ => wt,
        }
    } else {
        PathBuf::from(task["folder"]["path"].as_str().unwrap_or_default())
    };
    if own {
        std::fs::create_dir_all(&folder)?;
    }
    // Its real path (macOS: /private/var/…), which is what the agent reports
    // and what step labels are shortened against.
    let folder = real_path(&folder).unwrap_or(folder);
    let files_dir = task_dir(task["id"].as_str().unwrap_or_default())?.join("files");
    let last = task["turns"].as_array().and_then(|t| t.last()).cloned();
    // A task whose folder moved (`retarget_task`) starts a fresh
    // conversation: its agent may not find the old one from the new place.
    let recap = task["folder"]["recap"] == true;
    let thread = last
        .as_ref()
        .filter(|_| !recap)
        .and_then(|t| t["thread"].as_str())
        .map(String::from);
    let message = if recap {
        let note = if task["effort"].is_object() {
            EFFORT_NOTE.replace(
                "{branch}",
                task["folder"]["branch"].as_str().unwrap_or_default(),
            )
        } else {
            String::new()
        };
        format!("{note}\n\n{}\n\n{prompt}", recap_text(task))
            .trim_start()
            .to_string()
    } else if own && thread.is_none() {
        format!("{OWN_FOLDER_NOTE}\n\n{prompt}")
    } else if task["effort"].is_object() && thread.is_none() {
        let note = EFFORT_NOTE.replace(
            "{branch}",
            task["folder"]["branch"].as_str().unwrap_or_default(),
        );
        format!("{note}\n\n{prompt}")
    } else {
        prompt.to_string()
    };
    // Where its copy was before the turn: what the turn's diff starts from
    // (the agent may commit on its own).
    let head_before = if copy {
        let wt = PathBuf::from(task["folder"]["worktree"].as_str().unwrap_or_default());
        crate::git::run(&wt, &["rev-parse", "HEAD"])
            .map(|h| h.trim().to_string())
            .ok()
    } else {
        None
    };
    let mut settings = entry["settings"].as_object().cloned().unwrap_or_default();
    for (k, v) in task["settings"].as_object().cloned().unwrap_or_default() {
        settings.insert(k, v);
    }
    let model = task["model"]
        .as_str()
        .or(entry["model"].as_str())
        .map(String::from);
    let mut turn = json!({
        "n": n,
        "at": now_iso(),
        "prompt": prompt,
        "model": model,
    });
    let billing = match billing_key(task, &entry, &d) {
        Ok(b) => b,
        Err(e) => {
            turn["status"] = Value::from("error");
            turn["error"] = Value::from(e.to_string());
            turn["billing"] = Value::from(task["key"].as_str().unwrap_or("signin"));
            return finish(task, turn);
        }
    };
    turn["billing"] = Value::from(
        billing
            .as_ref()
            .map(|b| b.2.clone())
            .unwrap_or_else(|| "signin".into()),
    );
    // Wait for a free slot (`agents_parallel`); the turn's time starts after.
    let _permit = match slots().try_acquire() {
        Ok(p) => Some(p),
        Err(_) => {
            emit(AgentEvent::Step {
                id: None,
                label: match super::agents_parallel() {
                    1 => "Waiting: one agent runs at a time (agents_parallel)".to_string(),
                    k => format!("Waiting: {k} agents run at a time (agents_parallel)"),
                },
                kind: Some("wait".into()),
            });
            slots().acquire().await.ok()
        }
    };
    let start = Instant::now();
    let before = own.then(|| folder_snapshot(&folder));
    let req = json!({
        "message": message,
        "folder": folder.to_string_lossy(),
        "access": match kind.as_str() {
            "own" => "write",
            "copy" => "copy",
            _ => "read",
        },
        "model": model,
        "thread": thread,
        "system": task["system"],
        "settings": Value::Object(settings),
    });
    let first = Mutex::new(None::<Instant>);
    let key = billing
        .as_ref()
        .map(|(var, value, _)| (var.as_str(), value.as_str()));
    // The turn's timeline: each step with its status, and the refusals.
    let timeline = Mutex::new(Vec::<Value>::new());
    let on_run_event = |ev: AgentEvent| {
        if matches!(ev, AgentEvent::Delta(_)) {
            if let Ok(mut f) = first.lock() {
                f.get_or_insert_with(Instant::now);
            }
        }
        if let Ok(mut tl) = timeline.lock() {
            match &ev {
                AgentEvent::Step { id, label, kind } => {
                    tl.push(json!({ "id": id, "label": label, "kind": kind, "status": "pending" }))
                }
                AgentEvent::ToolStatus { id, status } => {
                    if let Some(e) = tl.iter_mut().rev().find(|e| e["id"] == id.as_str()) {
                        e["status"] = Value::from(status.as_str());
                    }
                }
                AgentEvent::Refused { label, reason } => {
                    tl.push(json!({ "label": label, "refused": reason }))
                }
                _ => {}
            }
        }
        emit(ev);
    };
    let result = if d["kind"] == "acp" {
        super::acp::run_acp(&d, &req, key, on_run_event).await
    } else {
        run::run_agent(&d, &req, key, on_run_event).await
    };
    let mut warnings = Vec::new();
    match result {
        Err(e) => {
            turn["status"] = Value::from("error");
            turn["error"] = Value::from(e.to_string());
        }
        Ok(mut out) => {
            let meta = std::mem::take(&mut out["metadata"]);
            turn["text"] = out["text"].take();
            turn["steps"] = out["steps"].take();
            turn["request"] = out["request"].take();
            turn["thread"] = out["session_id"].take();
            let cost_total = meta["cost_usd"].as_f64();
            let before_cost = last
                .as_ref()
                .filter(|t| t["thread"].is_string() && t["thread"] == turn["thread"])
                .and_then(|t| t["cost_total"].as_f64())
                .unwrap_or(0.0);
            if let Some(c) = cost_total {
                turn["cost_usd"] =
                    Value::from(((c - before_cost).max(0.0) * 1_000_000.0).round() / 1_000_000.0);
                turn["cost_total"] = Value::from(c);
            }
            let mut usage = Map::new();
            for k in ["input_tokens", "output_tokens", "turns"] {
                if let Some(v) = meta.get(k).filter(|v| !v.is_null()) {
                    usage.insert(k.into(), v.clone());
                }
            }
            turn["usage"] = Value::Object(usage);
            if let Some(dn) = meta["denied"].as_array().filter(|d| !d.is_empty()) {
                turn["denied"] = Value::Array(dn.clone());
            }
            for w in out["warnings"].as_array().into_iter().flatten() {
                if let Some(w) = w.as_str() {
                    warnings.push(w.to_string());
                }
            }
            match out["error"].as_str() {
                Some(e) => {
                    turn["status"] = Value::from("error");
                    turn["error"] = Value::from(e);
                }
                None => turn["status"] = Value::from("done"),
            }
        }
    }
    if copy {
        // What it changed in its copy (a failed run's too), committed there
        // and saved as a diff.
        let wt = PathBuf::from(task["folder"]["worktree"].as_str().unwrap_or_default());
        let message = commit_message(task, n, prompt, model.as_deref());
        match save_changes(&wt, &files_dir, n, &message, head_before.as_deref()) {
            Ok(Some(diff)) => turn["diff"] = diff,
            Ok(None) => {}
            Err(e) => warnings.push(format!("couldn't save its changes: {e}")),
        }
    }
    if let Some(before) = &before {
        // What it made in its folder (a failed run's too).
        let (made, w) = collect_own_files(&folder, before, &files_dir, n);
        turn["files"] = Value::Array(made);
        warnings.extend(w);
    }
    let mut stats = Map::new();
    stats.insert(
        "total_ms".into(),
        Value::from(start.elapsed().as_millis() as u64),
    );
    if let Some(f) = first.lock().ok().and_then(|f| *f) {
        stats.insert(
            "first_token_ms".into(),
            Value::from(f.duration_since(start).as_millis() as u64),
        );
    }
    turn["stats"] = Value::Object(stats);
    let tl = timeline.into_inner().unwrap_or_default();
    if !tl.is_empty() {
        turn["timeline"] = Value::Array(tl);
    }
    if !warnings.is_empty() {
        turn["warnings"] = json!(warnings);
    }
    finish(task, turn)
}

/// The turns so far, for an agent starting a fresh conversation on a task
/// whose folder moved: each prompt and answer (cut), as data.
fn recap_text(task: &Value) -> String {
    const ANSWER_CHARS: usize = 4000;
    let mut out = String::from(
        "[This task's folder moved, so your earlier conversation couldn't be resumed. What was asked and answered so far, for context (the files are as you left them):]",
    );
    for t in task["turns"].as_array().into_iter().flatten() {
        let answer: String = t["text"]
            .as_str()
            .or(t["error"].as_str())
            .unwrap_or("")
            .chars()
            .take(ANSWER_CHARS)
            .collect();
        out.push_str(&format!(
            "\n\n<turn n=\"{}\">\n<asked>\n{}\n</asked>\n<answered>\n{}\n</answered>\n</turn>",
            t["n"],
            t["prompt"].as_str().unwrap_or("").trim(),
            answer.trim()
        ));
    }
    out
}

/// Point a task at its folder's new place (an effort's worktree moved out
/// of `.git`): `old` → `new` at the start of its folder's `worktree` and
/// `path`. Its next turn starts a fresh conversation with a recap (the
/// agent may not find the old one from the new place).
pub(crate) fn retarget_task(id: &str, old: &str, new: &str) -> Result<(), HostError> {
    let Ok(mut task) = read_task(id) else {
        return Ok(());
    };
    for k in ["worktree", "path"] {
        if let Some(rest) = task["folder"][k].as_str().and_then(|p| p.strip_prefix(old)) {
            task["folder"][k] = Value::from(format!("{new}{rest}"));
        }
    }
    task["folder"]["recap"] = Value::Bool(true);
    write_task(&task)
}

/// Add `turn` to `task` and save it (a recap, once given, isn't again).
fn finish(task: &mut Value, turn: Value) -> Result<(), HostError> {
    if let Some(f) = task["folder"].as_object_mut() {
        f.remove("recap");
    }
    task["turns"].as_array_mut().unwrap().push(turn);
    task["updated"] = Value::from(now_iso());
    write_task(task)
}

/// A task, as saved.
pub fn get_task(id: &str) -> Result<Value, HostError> {
    read_task(id)
}

/// Every task, most recently used first: `[{id, agent, title, created,
/// updated, turns, folder, status, size}]` (`status`: its last turn's).
pub fn list_tasks() -> Result<Vec<Value>, HostError> {
    let Ok(rd) = std::fs::read_dir(tasks_dir()) else {
        return Ok(Vec::new());
    };
    let mut out: Vec<Value> = rd
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_string_lossy().to_string();
            let t = read_task(&id).ok()?;
            let turns = t["turns"].as_array().cloned().unwrap_or_default();
            Some(json!({
                "id": id,
                "agent": t["agent"],
                "title": t["title"],
                "created": t["created"],
                "updated": t["updated"],
                "turns": turns.len(),
                "folder": t["folder"],
                "effort": t["effort"]["name"],
                "status": turns.last().map(|x| x["status"].clone()).unwrap_or(Value::Null),
                "size": dir_size(&e.path()),
            }))
        })
        .collect();
    out.sort_by(|a, b| b["updated"].as_str().cmp(&a["updated"].as_str()));
    Ok(out)
}

/// The most recently used task's id.
pub fn latest_task_id() -> Result<Option<String>, HostError> {
    Ok(list_tasks()?
        .first()
        .and_then(|t| t["id"].as_str().map(String::from)))
}

/// Delete tasks: the ones named, and every one last used before
/// `older_than` (`30d`, or a UTC date). With `dry_run`, only says which.
/// `{removed: [id…], freed, dry_run}`.
pub fn remove_tasks(
    ids: &[String],
    older_than: Option<&str>,
    dry_run: bool,
) -> Result<Value, HostError> {
    let all = list_tasks()?;
    for id in ids {
        task_dir(id)?;
        let Some(t) = all.iter().find(|t| t["id"] == id.as_str()) else {
            return Err(HostError::Invalid(format!("no task {id:?}")));
        };
        if let Some(e) = t["effort"].as_str() {
            return Err(HostError::Invalid(format!(
                "task {id} is an attempt of the effort {e}: it goes when the effort does (lexi effort rm {e})"
            )));
        }
    }
    let before = older_than.map(cutoff).transpose()?;
    let gone: Vec<&Value> = all
        .iter()
        .filter(|t| {
            ids.iter().any(|x| t["id"] == x.as_str())
                || t["effort"].is_null()
                    && before
                        .as_deref()
                        .is_some_and(|b| t["updated"].as_str().is_some_and(|u| u < b))
        })
        .collect();
    if !dry_run {
        for t in &gone {
            delete_task(t["id"].as_str().unwrap_or_default())?;
        }
    }
    Ok(json!({
        "removed": gone.iter().map(|t| t["id"].clone()).collect::<Vec<_>>(),
        "freed": gone.iter().map(|t| t["size"].as_u64().unwrap_or(0)).sum::<u64>(),
        "dry_run": dry_run,
    }))
}

/// Delete a task's folder, and its copy's worktree and branch.
pub(crate) fn delete_task(id: &str) -> Result<(), HostError> {
    let dir = task_dir(id)?;
    if let Ok(t) = read_task(id) {
        if t["folder"]["kind"] == "copy" {
            let f = &t["folder"];
            crate::git::remove_worktree(
                f["repo"].as_str().map(Path::new),
                Path::new(f["worktree"].as_str().unwrap_or_default()),
                f["branch"].as_str().unwrap_or_default(),
            );
        }
    }
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    Ok(())
}

/// The commit Lexi makes at the end of turn `n` in a copy: `lexi: turn N
/// (agent)`; in an effort's attempt, `turn N: <the prompt's first line>`
/// with trailers saying where it came from (`docs/efforts-design.md` §4.3).
fn commit_message(task: &Value, n: usize, prompt: &str, model: Option<&str>) -> String {
    let agent = task["agent"].as_str().unwrap_or_default();
    let Some(effort) = task["effort"]["name"].as_str() else {
        return format!("lexi: turn {n} ({agent})");
    };
    let first: String = prompt
        .trim()
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(64)
        .collect();
    let mut m = format!("turn {n}: {first}\n\nLexi-Effort: {effort}\nLexi-Agent: {agent}\n");
    if let Some(model) = model {
        m.push_str(&format!("Lexi-Model: {model}\n"));
    }
    m.push_str(&format!(
        "Lexi-Round: {}\n",
        task["effort"]["round"].as_u64().unwrap_or(1)
    ));
    m
}

/// Move an effort's task to round `n`: its next commits say so.
pub(crate) fn set_task_round(id: &str, n: u64) -> Result<(), HostError> {
    let mut t = read_task(id)?;
    if t["effort"].is_object() {
        t["effort"]["round"] = Value::from(n);
        write_task(&t)?;
    }
    Ok(())
}

/// Mark a task as part of effort `name` (a review): kept as long as the
/// effort is, like its attempts.
pub(crate) fn tag_task(id: &str, name: &str, round: u64, role: &str) -> Result<(), HostError> {
    let mut t = read_task(id)?;
    t["effort"] = json!({ "name": name, "round": round, "role": role });
    write_task(&t)
}

/// Delete a task's record only (an effort's attempt, whose worktree and
/// branch the effort looks after).
pub(crate) fn forget_task(id: &str) -> Result<(), HostError> {
    let dir = task_dir(id)?;
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    Ok(())
}

/// After a turn in a copy: commit what the agent left uncommitted in its
/// worktree (as `message`) and save what the turn changed — from `before`,
/// where the worktree was when it started (the agent may have committed
/// too), else the commit's parent — as `files/t<N>.diff`: `{path, files,
/// insertions, deletions, paths, commit, parent, commits}`, or None when
/// nothing changed.
fn save_changes(
    wt: &Path,
    files_dir: &Path,
    n: usize,
    message: &str,
    before: Option<&str>,
) -> Result<Option<Value>, String> {
    let made = crate::git::commit_all(wt, message)?;
    let commit = crate::git::run(wt, &["rev-parse", "HEAD"])?
        .trim()
        .to_string();
    let parent = match (before, made) {
        (Some(b), _) => b.to_string(),
        (None, Some((_, p))) => p,
        (None, None) => return Ok(None),
    };
    if commit == parent {
        return Ok(None);
    }
    let commits = crate::git::run(wt, &["rev-list", "--count", &format!("{parent}..{commit}")])?
        .trim()
        .parse::<u64>()
        .unwrap_or(1);
    let diff = crate::git::run(wt, &["diff", "--binary", "--no-renames", &parent, &commit])?;
    let stat = crate::git::run(wt, &["diff", "--numstat", "--no-renames", &parent, &commit])?;
    let (paths, ins, del) = crate::git::numstat(&stat);
    std::fs::create_dir_all(files_dir).map_err(|e| e.to_string())?;
    let file = files_dir.join(format!("t{n}.diff"));
    std::fs::write(&file, diff).map_err(|e| e.to_string())?;
    Ok(Some(json!({
        "path": file.to_string_lossy(),
        "files": paths.len(),
        "insertions": ins,
        "deletions": del,
        "paths": paths,
        "commit": commit,
        "parent": parent,
        "commits": commits,
    })))
}

/// Put a copy task's changes into your folder: everything it changed up to
/// turn `turn` (default its last) that isn't there yet, with `git apply` at
/// the repository's top, after `git apply --check` (nothing changes when
/// they don't apply cleanly). Nothing is committed. With `dry_run`, only
/// checks. `{task, agent, turn, folder, files, insertions, deletions,
/// paths, applied, dry_run}`; the task's `applied` (`{commit, turn, at}`)
/// says how far it's been applied, so a later Apply adds only what's new.
pub fn apply_task(
    id: Option<&str>,
    turn: Option<usize>,
    dry_run: bool,
) -> Result<Value, HostError> {
    let id = match id {
        Some(i) => i.to_string(),
        None => {
            latest_task_id()?.ok_or_else(|| HostError::Invalid("there's no task yet".into()))?
        }
    };
    let mut task = read_task(&id)?;
    if task["folder"]["kind"] != "copy" {
        return Err(HostError::Invalid(format!(
            "task {id} didn't work in a copy of a folder of yours (--copy): there's nothing to apply"
        )));
    }
    let agent = task["agent"].as_str().unwrap_or_default().to_string();
    let turns = task["turns"].as_array().cloned().unwrap_or_default();
    let upto = turn.unwrap_or(turns.len());
    if upto == 0 || upto > turns.len() {
        return Err(HostError::Invalid(format!("task {id} has no turn {upto}")));
    }
    let diffs: Vec<(u64, Value)> = turns
        .iter()
        .take(upto)
        .filter(|t| t["diff"]["commit"].is_string())
        .map(|t| (t["n"].as_u64().unwrap_or(0), t["diff"].clone()))
        .collect();
    let Some((last_n, last)) = diffs.last().cloned() else {
        return Err(HostError::Invalid(format!(
            "{agent} changed nothing up to turn {upto}"
        )));
    };
    let mine = task["folder"]["path"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let repo = PathBuf::from(task["folder"]["repo"].as_str().unwrap_or_default());
    let target = last["commit"].as_str().unwrap_or_default().to_string();
    let ancestor =
        |a: &str, b: &str| crate::git::run(&repo, &["merge-base", "--is-ancestor", a, b]).is_ok();
    let from = match task["applied"]["commit"].as_str() {
        Some(a) if a == target || ancestor(&target, a) => {
            return Err(HostError::Invalid(format!(
                "{agent}'s changes up to turn {last_n} are already in your folder (applied through turn {})",
                task["applied"]["turn"]
            )))
        }
        Some(a) if ancestor(a, &target) => a.to_string(),
        _ => diffs[0].1["parent"].as_str().unwrap_or_default().to_string(),
    };
    let gone = |e: String| {
        HostError::Invalid(format!(
            "{agent}'s changes aren't in the repository any more: {e}"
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
    crate::git::run_with(&repo, &["apply", "--check", "-"], Some(patch.as_bytes())).map_err(|e| {
        HostError::Invalid(format!(
            "{agent}'s changes don't apply cleanly to {mine} (those files changed there since), so nothing was changed. git said: {e}"
        ))
    })?;
    if !dry_run {
        crate::git::run_with(&repo, &["apply", "-"], Some(patch.as_bytes()))
            .map_err(HostError::Invalid)?;
        task["applied"] = json!({ "commit": target, "turn": last_n, "at": now_iso() });
        write_task(&task)?;
    }
    Ok(json!({
        "task": id,
        "agent": agent,
        "turn": last_n,
        "folder": mine,
        "files": paths.len(),
        "insertions": ins,
        "deletions": del,
        "paths": paths,
        "applied": !dry_run,
        "dry_run": dry_run,
    }))
}

/// What a copy task changed, file by file (`docs/coding-app-design.md`
/// §5.5): the whole task — from where its first change started to its last
/// turn's commit — or one turn (`turn`). `{task, agent, turn (null: all),
/// from, to, files: [{path, status, insertions, deletions, binary, patch,
/// cut}], insertions, deletions, applied}` (`applied`: how far it's been
/// put into your folder, as in [`apply_task`]).
pub fn task_diff(id: Option<&str>, turn: Option<usize>) -> Result<Value, HostError> {
    let id = match id {
        Some(i) => i.to_string(),
        None => {
            latest_task_id()?.ok_or_else(|| HostError::Invalid("there's no task yet".into()))?
        }
    };
    let task = read_task(&id)?;
    if task["folder"]["kind"] != "copy" {
        return Err(HostError::Invalid(format!(
            "task {id} didn't work in a copy of a folder of yours (--copy): it has no changes"
        )));
    }
    let agent = task["agent"].as_str().unwrap_or_default().to_string();
    let turns = task["turns"].as_array().cloned().unwrap_or_default();
    let changed: Vec<&Value> = turns
        .iter()
        .filter(|t| t["diff"]["commit"].is_string())
        .filter(|t| turn.is_none_or(|n| t["n"].as_u64() == Some(n as u64)))
        .collect();
    if let Some(n) = turn {
        if n == 0 || n > turns.len() {
            return Err(HostError::Invalid(format!("task {id} has no turn {n}")));
        }
    }
    let (Some(first), Some(last)) = (changed.first(), changed.last()) else {
        return Err(HostError::Invalid(match turn {
            Some(n) => format!("{agent} changed nothing in turn {n}"),
            None => format!("{agent} hasn't changed anything"),
        }));
    };
    let from = first["diff"]["parent"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let to = last["diff"]["commit"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let repo = PathBuf::from(task["folder"]["repo"].as_str().unwrap_or_default());
    let (files, ins, del) = crate::git::file_diffs(&repo, &from, &to, crate::git::FILE_PATCH_CHARS)
        .map_err(|e| {
            HostError::Invalid(format!(
                "{agent}'s changes aren't in the repository any more: {e}"
            ))
        })?;
    Ok(json!({
        "task": id,
        "agent": agent,
        "turn": turn,
        "from": from,
        "to": to,
        "files": files,
        "insertions": ins,
        "deletions": del,
        "applied": task["applied"],
    }))
}

/// Starting a task: keep the last `agent_tasks_keep` (default 50; 0 keeps
/// them all), removing the least recently used past it (not `except`).
fn apply_retention(except: &str) {
    let keep = config::load_config()
        .ok()
        .and_then(|c| c.get("agent_tasks_keep").and_then(config::whole_number))
        .unwrap_or(DEFAULT_AGENT_TASKS_KEEP) as usize;
    if keep == 0 {
        return;
    }
    // An effort's attempts stay as long as the effort does.
    let all: Vec<Value> = list_tasks()
        .unwrap_or_default()
        .into_iter()
        .filter(|t| t["effort"].is_null())
        .collect();
    // The new task isn't saved yet: it takes one of the places.
    for t in all.iter().skip(keep.saturating_sub(1)) {
        if let Some(id) = t["id"].as_str().filter(|i| *i != except) {
            let _ = delete_task(id);
        }
    }
}

/// At most this many files come back with a turn, each at most this big.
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
                out.insert(rel, (m.len(), crate::sessions::mtime_ns(&m)));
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

/// After a run in a task's own folder: the files it made or changed
/// (against `before`), copied to `files/t<N>-<name>` — pictures as
/// `{type: image, path, media_type, name}`, anything else as `{type: file,
/// path, name, size}` — and warnings for any left out.
fn collect_own_files(
    dir: &Path,
    before: &std::collections::BTreeMap<String, (u64, u64)>,
    files_dir: &Path,
    n: usize,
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
        let dest = files_dir.join(format!("t{n}-{flat}"));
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
