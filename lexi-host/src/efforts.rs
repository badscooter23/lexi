//! Efforts (`docs/efforts-design.md`, step E1): one change you want in a
//! git repository of yours, made by an agent and shipped as one pull
//! request. The repository is the project: nothing about it is kept in
//! Lexi's home.
//!
//! - **Start** ([`start_effort`]): the goal, the base branch it starts from
//!   (the remote's default branch, else `main`/`master`, else the one
//!   you're on), and the agent. Its record is
//!   `<repo>/.git/lexi/efforts/<name>/effort.json` — local to the clone,
//!   never committed.
//! - **Implement** ([`implement`]): the agent's attempt, an agent task in
//!   its own worktree (`.git/lexi/worktrees/<name>/<agent>`) on its own
//!   branch (`lexi/<name>/<agent>`). Each turn ends in a commit there, with
//!   trailers saying where it came from; the agent is told not to push.
//!   [`continue_attempt`] gives it more to do.
//! - **Ship** ([`ship`]): the result becomes the pull request's branch
//!   (`<name>`) — squashed into one commit authored by you, with the agents
//!   as co-authors, or its commits as they are — which is pushed, and the
//!   pull request opened with `gh`. Shipping again adds commits; it never
//!   force-pushes.
//! - **Close** ([`close_effort`]): its worktrees and `lexi/<name>/…`
//!   branches go (the pull request's branch, and any you keep, stay); the
//!   record stays until [`remove_efforts`].
//!
//! Your working copy is never used: no checkout, stash or commit there, and
//! no branch of yours is changed.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::agents::{self, AgentEvent, EffortCopy};
use crate::git;
use crate::sessions::now_iso;
use crate::{config, HostError};

/// Where Lexi's branches go, unless `.lexi.yaml` says (`branch_prefix`).
const DEFAULT_PREFIX: &str = "lexi/";

/// The agent an effort uses when none is named and `.lexi.yaml` names none.
const DEFAULT_AGENT: &str = "claude-code";

fn invalid(e: impl Into<String>) -> HostError {
    HostError::Invalid(e.into())
}

/// A repository: its top folder, and where Lexi keeps its state there
/// (`lexi/` in the repository's git folder — the main one, for a worktree).
struct Repo {
    top: PathBuf,
    state: PathBuf,
}

fn open_repo(path: &str) -> Result<Repo, HostError> {
    let p = agents::expand_home(if path.trim().is_empty() {
        "."
    } else {
        path.trim()
    });
    let real =
        agents::real_path(&p).map_err(|_| invalid(format!("{} isn't a folder", p.display())))?;
    let top = git::run(&real, &["rev-parse", "--show-toplevel"]).map_err(|e| {
        if e.contains("not a git repository") {
            invalid(format!(
                "{} isn't in a git repository: an effort works on one",
                real.display()
            ))
        } else {
            invalid(e)
        }
    })?;
    let top = PathBuf::from(top.trim());
    let top = agents::real_path(&top).unwrap_or(top);
    let common = git::run(&top, &["rev-parse", "--git-common-dir"]).map_err(invalid)?;
    let common = PathBuf::from(common.trim());
    let common = if common.is_relative() {
        top.join(common)
    } else {
        common
    };
    Ok(Repo {
        top,
        state: common.join("lexi"),
    })
}

fn effort_dir(r: &Repo, name: &str) -> Result<PathBuf, HostError> {
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(invalid(format!("invalid effort name {name:?}")));
    }
    Ok(r.state.join("efforts").join(name))
}

fn read_effort(r: &Repo, name: &str) -> Result<Value, HostError> {
    let path = effort_dir(r, name)?.join("effort.json");
    let text = std::fs::read_to_string(&path)
        .map_err(|_| invalid(format!("no effort {name:?} in {}", r.top.display())))?;
    Ok(serde_json::from_str(&text)?)
}

/// Save an effort (its `updated` is now).
fn write_effort(r: &Repo, e: &mut Value) -> Result<(), HostError> {
    e["updated"] = Value::from(now_iso());
    let dir = effort_dir(r, e["name"].as_str().unwrap_or_default())?;
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join("effort.json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(e)?)?;
    std::fs::rename(&tmp, dir.join("effort.json"))?;
    Ok(())
}

/// Every effort's record in the repository.
fn all_efforts(r: &Repo) -> Vec<Value> {
    let Ok(rd) = std::fs::read_dir(r.state.join("efforts")) else {
        return Vec::new();
    };
    let mut out: Vec<Value> = rd
        .flatten()
        .filter_map(|d| read_effort(r, &d.file_name().to_string_lossy()).ok())
        .collect();
    out.sort_by(|a, b| b["updated"].as_str().cmp(&a["updated"].as_str()));
    out
}

/// The effort named, else the most recently used one that isn't closed.
fn find_effort(r: &Repo, name: Option<&str>) -> Result<Value, HostError> {
    if let Some(n) = name.filter(|n| !n.is_empty()) {
        return read_effort(r, n);
    }
    let all = all_efforts(r);
    all.iter()
        .find(|e| e["status"] != "closed")
        .cloned()
        .ok_or_else(|| {
            invalid(if all.is_empty() {
                format!(
                    "there's no effort in {} yet: lexi effort start \"the change you want\"",
                    r.top.display()
                )
            } else {
                format!(
                    "every effort in {} is closed: name one, or start another",
                    r.top.display()
                )
            })
        })
}

fn require_open(e: &Value) -> Result<(), HostError> {
    if e["status"] == "closed" {
        return Err(invalid(format!(
            "the effort {} is closed",
            e["name"].as_str().unwrap_or_default()
        )));
    }
    Ok(())
}

/// Agents work in a repository of yours only once you've said they may.
fn ensure_trusted(r: &Repo, trust: bool) -> Result<(), HostError> {
    if agents::path_trusted(&r.top) {
        return Ok(());
    }
    if trust {
        agents::trust_folder(&r.top.to_string_lossy())?;
        return Ok(());
    }
    Err(invalid(format!(
        "agents haven't been allowed to work in {} yet: trust it first (lexi agents trust PATH, or --yes)",
        r.top.display()
    )))
}

/// The repository's own settings, `.lexi.yaml` at its top (none: Null).
fn repo_settings(top: &Path) -> Result<Value, HostError> {
    let Ok(text) = std::fs::read_to_string(top.join(".lexi.yaml")) else {
        return Ok(Value::Null);
    };
    serde_yaml::from_str::<Value>(&text)
        .map_err(|e| invalid(format!("{}: {e}", top.join(".lexi.yaml").display())))
}

fn branch_exists(top: &Path, branch: &str) -> bool {
    git::run(
        top,
        &[
            "rev-parse",
            "--verify",
            "-q",
            &format!("refs/heads/{branch}"),
        ],
    )
    .is_ok()
}

fn rev(top: &Path, what: &str) -> Option<String> {
    git::run(top, &["rev-parse", "--verify", "-q", what])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// The branch an effort starts from when none is named: the remote's
/// default branch, else `main` or `master`, else the one you're on.
fn default_base(top: &Path) -> Result<String, HostError> {
    if let Ok(o) = git::run(
        top,
        &["symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD"],
    ) {
        if let Some(b) = o.trim().strip_prefix("origin/") {
            if branch_exists(top, b) {
                return Ok(b.to_string());
            }
        }
    }
    for b in ["main", "master"] {
        if branch_exists(top, b) {
            return Ok(b.to_string());
        }
    }
    match git::run(top, &["symbolic-ref", "-q", "--short", "HEAD"]) {
        Ok(b) if !b.trim().is_empty() => Ok(b.trim().to_string()),
        _ => Err(invalid(
            "which branch should the change start from? Name one (--base)",
        )),
    }
}

/// An effort's name from its goal: the first line's words, lower case,
/// joined by `-`, at most 40 characters.
fn slug(goal: &str) -> String {
    let mut out = String::new();
    for word in goal
        .lines()
        .next()
        .unwrap_or("")
        .split(|c: char| !c.is_ascii_alphanumeric())
    {
        let w = word.to_ascii_lowercase();
        if w.is_empty() {
            continue;
        }
        if !out.is_empty() && out.len() + 1 + w.len() > 40 {
            break;
        }
        if !out.is_empty() {
            out.push('-');
        }
        out.push_str(&w[..w.len().min(40)]);
    }
    if out.is_empty() {
        "effort".into()
    } else {
        out
    }
}

/// `base`, or `base-2`, `base-3`…: a name no effort, branch or Lexi branch
/// folder in the repository has.
fn unique_name(r: &Repo, base: &str, prefix: &str) -> Result<String, HostError> {
    for n in 1..1000 {
        let name = if n == 1 {
            base.to_string()
        } else {
            format!("{base}-{n}")
        };
        let taken = effort_dir(r, &name)?.exists()
            || branch_exists(&r.top, &name)
            || git::run(
                &r.top,
                &[
                    "for-each-ref",
                    "--count=1",
                    "--format=%(refname)",
                    &format!("refs/heads/{prefix}{name}/"),
                ],
            )
            .is_ok_and(|o| !o.trim().is_empty());
        if !taken {
            return Ok(name);
        }
    }
    Err(invalid("couldn't find a free name for the effort"))
}

fn check_branch_name(top: &Path, branch: &str) -> Result<(), HostError> {
    git::run(top, &["check-ref-format", &format!("refs/heads/{branch}")])
        .map(|_| ())
        .map_err(|_| invalid(format!("{branch:?} isn't a branch name git takes")))
}

/// Start an effort (nothing runs yet: [`implement`] does). `spec` is
/// `{repo? (a folder in the repository; default the current one), goal,
/// base? (a branch), agent?, model?, key? ("anthropic#work"), settings?,
/// system?, trust? (let agents work in the repository, remembered)}`.
/// Returns the effort: `{version, name, goal, repo, base: {branch, commit},
/// shape: "solo", status: open|shipped|closed, branch_prefix, created,
/// updated, attempts: [{agent, round, branch, worktree, task, model?, key?,
/// settings, system?}], result, shipped: []}`.
pub fn start_effort(spec: &Value) -> Result<Value, HostError> {
    let goal = spec["goal"]
        .as_str()
        .map(str::trim)
        .filter(|g| !g.is_empty())
        .ok_or_else(|| invalid("an effort needs a goal: the change you want"))?;
    let r = open_repo(spec["repo"].as_str().unwrap_or("."))?;
    ensure_trusted(&r, spec["trust"] == true)?;
    let settings = repo_settings(&r.top)?;
    let mut prefix = settings["branch_prefix"]
        .as_str()
        .filter(|p| !p.trim().is_empty())
        .unwrap_or(DEFAULT_PREFIX)
        .trim()
        .to_string();
    if !prefix.ends_with('/') {
        prefix.push('/');
    }
    let base = match spec["base"]
        .as_str()
        .map(str::trim)
        .filter(|b| !b.is_empty())
    {
        Some(b) => {
            if !branch_exists(&r.top, b) {
                return Err(invalid(format!(
                    "there's no branch {b} in {}",
                    r.top.display()
                )));
            }
            b.to_string()
        }
        None => default_base(&r.top)?,
    };
    let commit = rev(&r.top, &format!("refs/heads/{base}^{{commit}}"))
        .ok_or_else(|| invalid(format!("{base} has no commit yet")))?;
    let agent = spec["agent"]
        .as_str()
        .filter(|a| !a.trim().is_empty())
        .map(|a| a.trim().to_string())
        .or_else(|| settings["agents"][0].as_str().map(String::from))
        .unwrap_or_else(|| DEFAULT_AGENT.to_string());
    let (_, d) = agents::agent(&agent)?;
    if let Some(k) = spec["key"].as_str().filter(|s| !s.is_empty()) {
        agents::parse_billing(&Value::from(k), &d)?;
    }
    let task_settings = spec["settings"].as_object().cloned().unwrap_or_default();
    agents::check_settings(&d, &task_settings)?;
    let name = unique_name(&r, &slug(goal), &prefix)?;
    let branch = format!("{prefix}{name}/{agent}");
    check_branch_name(&r.top, &branch)?;
    let mut attempt = json!({
        "agent": agent,
        "round": 1,
        "branch": branch,
        "worktree": r.state.join("worktrees").join(&name).join(&agent).to_string_lossy(),
        "task": null,
        "settings": task_settings,
    });
    for k in ["model", "key", "system"] {
        if let Some(v) = spec[k].as_str().filter(|s| !s.trim().is_empty()) {
            attempt[k] = Value::from(v);
        }
    }
    let now = now_iso();
    let mut e = json!({
        "version": 1,
        "name": name,
        "goal": goal,
        "repo": r.top.to_string_lossy(),
        "base": { "branch": base, "commit": commit },
        "shape": "solo",
        "status": "open",
        "branch_prefix": prefix,
        "created": now,
        "attempts": [attempt],
        "result": null,
        "shipped": [],
    });
    write_effort(&r, &mut e)?;
    Ok(view(&r, e))
}

/// Run an effort's attempt: its agent's first turn, on the goal, in its own
/// worktree. Returns the effort, as [`get_effort`] shows it.
pub async fn implement<F: FnMut(AgentEvent)>(
    repo: &str,
    name: Option<&str>,
    mut on_event: F,
) -> Result<Value, HostError> {
    let r = open_repo(repo)?;
    let mut e = find_effort(&r, name)?;
    require_open(&e)?;
    ensure_trusted(&r, false)?;
    let ename = e["name"].as_str().unwrap_or_default().to_string();
    let Some(i) = e["attempts"]
        .as_array()
        .and_then(|a| a.iter().position(|x| x["task"].is_null()))
    else {
        return Err(invalid(format!(
            "{ename}'s attempt has started already: lexi effort continue gives it more to do"
        )));
    };
    let a = e["attempts"][i].clone();
    let spec = json!({
        "agent": a["agent"],
        "prompt": e["goal"],
        "model": a["model"],
        "key": a["key"],
        "settings": a["settings"],
        "system": a["system"],
    });
    let copy = EffortCopy {
        effort: ename.clone(),
        round: a["round"].as_u64().unwrap_or(1),
        repo: r.top.clone(),
        base: e["base"]["commit"].as_str().unwrap_or_default().to_string(),
        worktree: PathBuf::from(a["worktree"].as_str().unwrap_or_default()),
        branch: a["branch"].as_str().unwrap_or_default().to_string(),
    };
    // The attempt's task is recorded as soon as it starts, so a run that's
    // stopped still belongs to the effort.
    let mut rec = e.clone();
    let result = agents::start_task(&spec, Some(copy), |ev| {
        if let AgentEvent::Started { task, .. } = &ev {
            if rec["attempts"][i]["task"].is_null() {
                rec["attempts"][i]["task"] = Value::from(task.as_str());
                let _ = write_effort(&r, &mut rec);
            }
        }
        on_event(ev);
    })
    .await;
    match result {
        Ok(task) => {
            e["attempts"][i]["task"] = task["id"].clone();
            write_effort(&r, &mut e)?;
            Ok(view(&r, e))
        }
        Err(err) => {
            // Nothing was saved for it: the attempt hasn't started.
            e["attempts"][i]["task"] = Value::Null;
            let _ = write_effort(&r, &mut e);
            Err(err)
        }
    }
}

/// The attempt `agent` names, else the effort's result, else its only one:
/// its index.
fn attempt_index(e: &Value, agent: Option<&str>) -> Result<usize, HostError> {
    let attempts = e["attempts"].as_array().cloned().unwrap_or_default();
    let name = e["name"].as_str().unwrap_or_default();
    if let Some(a) = agent.filter(|a| !a.is_empty()) {
        return attempts
            .iter()
            .position(|x| x["agent"] == a)
            .ok_or_else(|| invalid(format!("{name} has no attempt by {a}")));
    }
    if let Some(r) = e["result"]["agent"].as_str() {
        if let Some(i) = attempts.iter().position(|x| x["agent"] == r) {
            return Ok(i);
        }
    }
    match attempts.len() {
        1 => Ok(0),
        0 => Err(invalid(format!("{name} has no attempt"))),
        _ => Err(invalid(format!(
            "{name} has several attempts: name the agent"
        ))),
    }
}

/// Another turn of an effort's attempt (`agent`'s, else the result's or
/// the only one): it picks up its own conversation, in its worktree.
/// Returns the effort.
pub async fn continue_attempt<F: FnMut(AgentEvent)>(
    repo: &str,
    name: Option<&str>,
    agent: Option<&str>,
    prompt: &str,
    on_event: F,
) -> Result<Value, HostError> {
    if prompt.trim().is_empty() {
        return Err(invalid("a turn needs a prompt"));
    }
    let r = open_repo(repo)?;
    let mut e = find_effort(&r, name)?;
    require_open(&e)?;
    ensure_trusted(&r, false)?;
    let i = attempt_index(&e, agent)?;
    let Some(task) = e["attempts"][i]["task"].as_str().map(String::from) else {
        return Err(invalid(format!(
            "{}'s attempt hasn't started: lexi effort implement",
            e["name"].as_str().unwrap_or_default()
        )));
    };
    agents::continue_task(Some(&task), prompt, on_event).await?;
    write_effort(&r, &mut e)?;
    Ok(view(&r, e))
}

/// An effort, with what each attempt has done: its `head`, `commits` and
/// diff against the base (`files`, `insertions`, `deletions`, `paths`), and
/// from its task `turns`, `status` (the last turn's) and `cost_usd`.
fn view(r: &Repo, mut e: Value) -> Value {
    let base = e["base"]["commit"].as_str().unwrap_or_default().to_string();
    for a in e["attempts"].as_array_mut().into_iter().flatten() {
        let branch = a["branch"].as_str().unwrap_or_default().to_string();
        match rev(&r.top, &format!("refs/heads/{branch}")) {
            Some(head) if !base.is_empty() => {
                let range = format!("{base}..{head}");
                let commits = git::run(&r.top, &["rev-list", "--count", &range])
                    .ok()
                    .and_then(|c| c.trim().parse::<u64>().ok())
                    .unwrap_or(0);
                let stat = git::run(&r.top, &["diff", "--numstat", "--no-renames", &base, &head])
                    .unwrap_or_default();
                let (paths, ins, del) = git::numstat(&stat);
                a["head"] = Value::from(head);
                a["commits"] = Value::from(commits);
                a["files"] = Value::from(paths.len());
                a["insertions"] = Value::from(ins);
                a["deletions"] = Value::from(del);
                a["paths"] = json!(paths);
            }
            _ => a["head"] = Value::Null,
        }
        if let Some(t) = a["task"].as_str().and_then(|id| agents::get_task(id).ok()) {
            let turns = t["turns"].as_array().cloned().unwrap_or_default();
            a["turns"] = Value::from(turns.len());
            a["status"] = turns
                .last()
                .map(|x| x["status"].clone())
                .unwrap_or(Value::Null);
            let cost: f64 = turns.iter().filter_map(|x| x["cost_usd"].as_f64()).sum();
            if turns.iter().any(|x| x["cost_usd"].is_number()) {
                a["cost_usd"] = Value::from((cost * 1_000_000.0).round() / 1_000_000.0);
            }
        }
    }
    e
}

/// An effort (the most recently used open one when `name` is None), with
/// what its attempts have done (see [`implement`]).
pub fn get_effort(repo: &str, name: Option<&str>) -> Result<Value, HostError> {
    let r = open_repo(repo)?;
    let e = find_effort(&r, name)?;
    Ok(view(&r, e))
}

/// The repository's efforts, most recently used first: `[{name, goal,
/// status, base, agents, created, updated, branch, pr}]` (`branch` and `pr`
/// once shipped).
pub fn list_efforts(repo: &str) -> Result<Vec<Value>, HostError> {
    let r = open_repo(repo)?;
    Ok(all_efforts(&r)
        .into_iter()
        .map(|e| {
            let last = e["shipped"]
                .as_array()
                .and_then(|s| s.last())
                .cloned()
                .unwrap_or(Value::Null);
            json!({
                "name": e["name"],
                "goal": e["goal"].as_str().unwrap_or("").lines().next().unwrap_or(""),
                "status": e["status"],
                "base": e["base"]["branch"],
                "agents": e["attempts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|a| a["agent"].clone())
                    .collect::<Vec<_>>(),
                "created": e["created"],
                "updated": e["updated"],
                "branch": last["branch"],
                "pr": e["shipped"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .rev()
                    .find_map(|s| s.get("pr").filter(|p| p.is_object()).cloned())
                    .unwrap_or(Value::Null),
            })
        })
        .collect())
}

/// The command that opens pull requests: `gh_command` in config.json (a
/// list: program and arguments), else `gh`.
fn gh_command() -> Vec<String> {
    config::load_config()
        .ok()
        .and_then(|c| c.get("gh_command").and_then(Value::as_array).cloned())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect::<Vec<_>>()
        })
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| vec!["gh".to_string()])
}

/// `gh pr create` in `top`: `{url, number}`, or what went wrong.
fn open_pr(
    top: &Path,
    base: &str,
    head: &str,
    title: &str,
    body: &str,
    draft: bool,
) -> Result<Value, String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let argv = gh_command();
    let mut c = Command::new(&argv[0]);
    c.args(&argv[1..])
        .args([
            "pr",
            "create",
            "--base",
            base,
            "--head",
            head,
            "--title",
            title,
            "--body-file",
            "-",
        ])
        .current_dir(top)
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if draft {
        c.arg("--draft");
    }
    let mut child = c.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!(
            "{} isn't installed (or isn't on PATH): GitHub's CLI opens the pull request (https://cli.github.com; or set gh_command in config.json)",
            argv[0]
        ),
        _ => format!("couldn't run {}: {e}", argv[0]),
    })?;
    if let Some(mut stdin) = child.stdin.take() {
        let body = body.as_bytes().to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&body);
        });
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let said = String::from_utf8_lossy(&out.stdout).to_string();
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            said.trim().to_string()
        } else {
            err
        });
    }
    let url = said
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| l.starts_with("http"))
        .ok_or_else(|| format!("{} didn't say where the pull request is: {said}", argv[0]))?
        .to_string();
    let number = url
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .and_then(|n| n.parse::<u64>().ok());
    Ok(json!({ "url": url, "number": number }))
}

/// Whether some worktree (your working copy, or another) has `branch`
/// checked out: moving it would change files under you.
fn checked_out(top: &Path, branch: &str) -> Option<String> {
    let list = git::run(top, &["worktree", "list", "--porcelain"]).ok()?;
    let mut path = None;
    for line in list.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            path = Some(p.to_string());
        } else if line == format!("branch refs/heads/{branch}") {
            return path;
        }
    }
    None
}

/// The first line of the latest turn's prompt in the attempt's task.
fn latest_prompt(a: &Value) -> Option<String> {
    let t = agents::get_task(a["task"].as_str()?).ok()?;
    let p = t["turns"].as_array()?.last()?["prompt"]
        .as_str()?
        .to_string();
    Some(p.trim().lines().next().unwrap_or("").to_string())
}

fn first_line(s: &str, max: usize) -> String {
    let line = s.trim().lines().next().unwrap_or("").trim();
    if line.chars().count() <= max {
        line.to_string()
    } else {
        let cut: String = line.chars().take(max.saturating_sub(1)).collect();
        format!("{}…", cut.trim_end())
    }
}

/// `2 files, +41 −7`.
fn diffstat(files: usize, ins: u64, del: u64) -> String {
    format!(
        "{files} file{}, +{ins} −{del}",
        if files == 1 { "" } else { "s" }
    )
}

/// Ship an effort: its result (the attempt `spec.agent` names, else the
/// result or the only one) becomes the pull request's branch, which is
/// pushed, and the pull request is opened (or, shipped before, updated by
/// the push). `spec` is `{agent?, squash? (default true: one commit by you,
/// with the agents as co-authors; false: its commits as they are), title?,
/// body?, branch? (the pull request's branch the first time; default the
/// effort's name), remote? (default origin), pr? (default true), draft?,
/// dry_run?}`. With `dry_run`, only says what it would do.
///
/// Returns `{effort, agent, branch, base, remote, squash, title, body,
/// files, insertions, deletions, paths, commits, from, head, commit?, pr,
/// dry_run, warnings}` (`pr`: `{url, number}`, or `"new"` in a dry run
/// that would open one). Pushing is the one thing Lexi does that leaves
/// your machine: a surface asks before it calls this.
pub fn ship(repo: &str, name: Option<&str>, spec: &Value) -> Result<Value, HostError> {
    let r = open_repo(repo)?;
    let mut e = find_effort(&r, name)?;
    require_open(&e)?;
    let ename = e["name"].as_str().unwrap_or_default().to_string();
    let squash = spec["squash"].as_bool().unwrap_or(true);
    let dry_run = spec["dry_run"] == true;
    let want_pr = spec["pr"].as_bool().unwrap_or(true);
    let remote = spec["remote"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("origin")
        .to_string();
    let i = attempt_index(&e, spec["agent"].as_str())?;
    let a = e["attempts"][i].clone();
    let agent = a["agent"].as_str().unwrap_or_default().to_string();
    let attempt_branch = a["branch"].as_str().unwrap_or_default().to_string();
    let head = rev(&r.top, &format!("refs/heads/{attempt_branch}")).ok_or_else(|| {
        invalid(format!(
            "{agent}'s branch {attempt_branch} isn't there: has the attempt run? (lexi effort implement)"
        ))
    })?;
    let base_commit = e["base"]["commit"].as_str().unwrap_or_default().to_string();
    let base_branch = e["base"]["branch"].as_str().unwrap_or_default().to_string();
    if head == base_commit {
        return Err(invalid(format!(
            "{agent} hasn't changed anything yet: there's nothing to ship"
        )));
    }
    let shipped = e["shipped"].as_array().cloned().unwrap_or_default();
    let last = shipped.last().cloned();
    let existing_pr = shipped
        .iter()
        .rev()
        .find_map(|s| s.get("pr").filter(|p| p.is_object()).cloned());
    let pr_branch = match &last {
        Some(l) => l["branch"].as_str().unwrap_or_default().to_string(),
        None => spec["branch"]
            .as_str()
            .map(str::trim)
            .filter(|b| !b.is_empty())
            .unwrap_or(&ename)
            .to_string(),
    };
    check_branch_name(&r.top, &pr_branch)?;
    let from = last
        .as_ref()
        .and_then(|l| l["attempt_commit"].as_str())
        .unwrap_or(&base_commit)
        .to_string();
    let new_work = from != head;
    if !new_work && (existing_pr.is_some() || !want_pr) {
        return Err(invalid(format!(
            "nothing new to ship: {pr_branch} already has {agent}'s work"
        )));
    }
    let ancestor =
        |a: &str, b: &str| git::run(&r.top, &["merge-base", "--is-ancestor", a, b]).is_ok();
    if new_work && !ancestor(&from, &head) {
        return Err(invalid(format!(
            "{attempt_branch} doesn't carry on from what was shipped ({}): nothing was changed",
            &from[..from.len().min(12)]
        )));
    }
    match &last {
        None if branch_exists(&r.top, &pr_branch) => {
            return Err(invalid(format!(
                "there's already a branch {pr_branch} in {}: ship to another one (--branch NAME)",
                r.top.display()
            )))
        }
        Some(l) => {
            let at = l["commit"].as_str().unwrap_or_default();
            match rev(&r.top, &format!("refs/heads/{pr_branch}")) {
                Some(now) if now != at => {
                    return Err(invalid(format!(
                        "{pr_branch} has moved since Lexi shipped it (it's at {}, not {}): bring it back, or ship to a new pull request",
                        &now[..now.len().min(12)],
                        &at[..at.len().min(12)]
                    )))
                }
                _ => {}
            }
            if new_work && !squash && l["squash"] == true && !ancestor(at, &head) {
                return Err(invalid(format!(
                    "{pr_branch} was shipped squashed: its commits can't be added as they are (ship with --squash)"
                )));
            }
        }
        None => {}
    }
    if new_work {
        if let Some(path) = checked_out(&r.top, &pr_branch) {
            return Err(invalid(format!(
                "{pr_branch} is checked out in {path}: switch that folder to another branch first, so moving it doesn't change files there"
            )));
        }
    }
    let stat =
        git::run(&r.top, &["diff", "--numstat", "--no-renames", &from, &head]).map_err(invalid)?;
    let (paths, ins, del) = git::numstat(&stat);
    let commits = git::run(&r.top, &["rev-list", "--count", &format!("{from}..{head}")])
        .ok()
        .and_then(|c| c.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let task = a["task"]
        .as_str()
        .and_then(|id| agents::get_task(id).ok())
        .unwrap_or(Value::Null);
    let turns = task["turns"].as_array().map_or(0, Vec::len);
    let goal = e["goal"].as_str().unwrap_or_default().to_string();
    let title = spec["title"]
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from)
        .unwrap_or_else(|| first_line(&goal, 72));
    let model = a["model"]
        .as_str()
        .map(|m| format!(" ({m})"))
        .unwrap_or_default();
    let body = spec["body"]
        .as_str()
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .map(String::from)
        .unwrap_or_else(|| {
            format!(
                "{goal}\n\n---\nMade with Lexi (the effort `{ename}`): one attempt, by {agent}{model} on `{attempt_branch}` — {turns} turn{}, {}.",
                if turns == 1 { "" } else { "s" },
                diffstat(paths.len(), ins, del)
            )
        });
    let mut out = json!({
        "effort": ename,
        "agent": agent,
        "branch": pr_branch,
        "base": base_branch,
        "remote": remote,
        "squash": squash,
        "title": title,
        "body": body,
        "files": paths.len(),
        "insertions": ins,
        "deletions": del,
        "paths": paths,
        "commits": commits,
        "from": from,
        "head": head,
        "pr": existing_pr.clone().unwrap_or(if want_pr { Value::from("new") } else { Value::Null }),
        "dry_run": dry_run,
        "warnings": [],
    });
    if dry_run {
        return Ok(out);
    }

    // The pull request's branch: a new commit on it (or its first).
    let commit = if new_work {
        let parent = last
            .as_ref()
            .and_then(|l| l["commit"].as_str())
            .unwrap_or(&base_commit)
            .to_string();
        let new = if squash {
            let (_, d) = agents::agent(&agent).unwrap_or((Value::Null, Value::Null));
            let subject = match &last {
                None => title.clone(),
                Some(_) => latest_prompt(&a)
                    .map(|p| first_line(&p, 72))
                    .filter(|p| !p.is_empty())
                    .unwrap_or_else(|| title.clone()),
            };
            let mut message = format!(
                "{subject}\n\nMade with Lexi: {agent}'s attempt{model}, {commits} commit{} on {attempt_branch}.\n\n",
                if commits == 1 { "" } else { "s" }
            );
            if let Some(co) = d["co_author"].as_str() {
                message.push_str(&format!("Co-authored-by: {co}\n"));
            }
            message.push_str(&format!("Lexi-Effort: {ename}\nLexi-Agent: {agent}\n"));
            let tree = format!("{head}^{{tree}}");
            git::run_as_you(
                &r.top,
                &["commit-tree", &tree, "-p", &parent, "-F", "-"],
                Some(message.as_bytes()),
            )
            .map_err(|e| invalid(format!("couldn't make the commit: {e}")))?
            .trim()
            .to_string()
        } else {
            head.clone()
        };
        let old = if last.is_some() { parent.as_str() } else { "" };
        git::run(
            &r.top,
            &[
                "update-ref",
                "-m",
                "lexi: ship",
                &format!("refs/heads/{pr_branch}"),
                &new,
                old,
            ],
        )
        .map_err(|e| invalid(format!("couldn't move {pr_branch}: {e}")))?;
        new
    } else {
        last.as_ref()
            .and_then(|l| l["commit"].as_str())
            .unwrap_or_default()
            .to_string()
    };
    out["commit"] = Value::from(commit.as_str());

    // Push it (your pre-push hook runs; never forced).
    let refspec = format!("refs/heads/{pr_branch}:refs/heads/{pr_branch}");
    git::run_as_you(&r.top, &["push", &remote, &refspec], None)
        .map_err(|err| invalid(format!("couldn't push {pr_branch} to {remote}: {err}")))?;

    let mut warnings = Vec::new();
    let mut pr = existing_pr.clone();
    if want_pr && pr.is_none() {
        match open_pr(
            &r.top,
            &base_branch,
            &pr_branch,
            &title,
            &body,
            spec["draft"] == true,
        ) {
            Ok(p) => pr = Some(p),
            Err(w) => warnings.push(format!(
                "pushed {pr_branch}, but couldn't open the pull request: {w}"
            )),
        }
    }
    let entry = json!({
        "at": now_iso(),
        "branch": pr_branch,
        "remote": remote,
        "squash": squash,
        "commit": commit,
        "agent": agent,
        "attempt_commit": head,
        "files": paths.len(),
        "insertions": ins,
        "deletions": del,
        "pr": pr.clone().unwrap_or(Value::Null),
    });
    let list = e["shipped"].as_array_mut().unwrap();
    match (new_work, list.last_mut()) {
        // Only the pull request was missing: the last ship now has one.
        (false, Some(l)) => l["pr"] = entry["pr"].clone(),
        _ => list.push(entry),
    }
    e["result"] = json!({ "agent": agent, "branch": attempt_branch });
    e["status"] = Value::from("shipped");
    write_effort(&r, &mut e)?;
    out["pr"] = pr.unwrap_or(Value::Null);
    out["warnings"] = json!(warnings);
    Ok(out)
}

/// Close an effort: remove its worktrees, and delete its attempts'
/// branches except the ones in `keep`. The pull request's branch stays,
/// and so does the record (until [`remove_efforts`]). Returns the effort.
pub fn close_effort(repo: &str, name: Option<&str>, keep: &[String]) -> Result<Value, HostError> {
    let r = open_repo(repo)?;
    let mut e = find_effort(&r, name)?;
    require_open(&e)?;
    let branches: Vec<String> = e["attempts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a["branch"].as_str().map(String::from))
        .collect();
    for k in keep {
        if !branches.contains(k) {
            return Err(invalid(format!(
                "{k} isn't one of the effort's branches ({})",
                branches.join(", ")
            )));
        }
    }
    close(&r, &mut e, keep)?;
    Ok(view(&r, e))
}

fn close(r: &Repo, e: &mut Value, keep: &[String]) -> Result<(), HostError> {
    let ename = e["name"].as_str().unwrap_or_default().to_string();
    for a in e["attempts"].as_array().cloned().unwrap_or_default() {
        if let Some(wt) = a["worktree"].as_str() {
            git::remove_worktree_only(Some(&r.top), Path::new(wt));
        }
        if let Some(b) = a["branch"]
            .as_str()
            .filter(|b| !keep.iter().any(|k| k == b))
        {
            let _ = git::run(&r.top, &["branch", "-D", b]);
        }
    }
    let dir = r.state.join("worktrees").join(&ename);
    if dir.exists() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    e["status"] = Value::from("closed");
    e["closed"] = Value::from(now_iso());
    if !keep.is_empty() {
        e["kept"] = json!(keep);
    }
    write_effort(r, e)
}

/// Delete efforts' records and their attempts' tasks (closing any that
/// aren't yet). `{removed: [name…]}`.
pub fn remove_efforts(repo: &str, names: &[String]) -> Result<Value, HostError> {
    let r = open_repo(repo)?;
    if names.is_empty() {
        return Err(invalid("name the efforts to delete"));
    }
    let mut found = Vec::new();
    for n in names {
        found.push(read_effort(&r, n)?);
    }
    for mut e in found {
        let keep: Vec<String> = e["kept"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|k| k.as_str().map(String::from))
            .collect();
        if e["status"] != "closed" {
            close(&r, &mut e, &keep)?;
        }
        for a in e["attempts"].as_array().into_iter().flatten() {
            if let Some(t) = a["task"].as_str() {
                agents::forget_task(t)?;
            }
        }
        let dir = effort_dir(&r, e["name"].as_str().unwrap_or_default())?;
        std::fs::remove_dir_all(dir)?;
    }
    Ok(json!({ "removed": names }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_come_from_the_goal() {
        assert_eq!(
            slug("Fix the upload retry!\nMore detail"),
            "fix-the-upload-retry"
        );
        assert_eq!(slug("   "), "effort");
        assert_eq!(slug("Ünïcode only"), "n-code-only");
        let long = slug("add a very long feature name that goes on and on and on forever");
        assert!(long.len() <= 40, "{long}");
        assert_eq!(long, "add-a-very-long-feature-name-that-goes");
    }

    #[test]
    fn first_lines_are_cut_to_fit() {
        assert_eq!(first_line("  short\nmore", 72), "short");
        assert_eq!(first_line("abcdefghij", 5), "abcd…");
    }
}
