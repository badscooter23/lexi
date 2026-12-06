//! Lexi Code's backend: the webview's calls, served in-process over
//! `lexi_host::agents` (`docs/coding-app-design.md` §4).
//!
//! - `GET /api/agents` — the agents, with their install and sign-in checks;
//! - `GET /api/drivers` — the drivers (their settings, for the edit dialog);
//! - `POST /api/agents/set` `{name, patch}` — change an agent;
//! - `GET /api/tasks` — every task, most recently used first;
//! - `POST /api/tasks/get` `{id}`, `POST /api/tasks/rm` `{ids}`;
//! - `POST /api/tasks/file` `{id, path}` — a file a task made: a picture as
//!   `{path, data_url}`, anything else as `{path, size}`;
//! - `GET /api/trusted`, `POST /api/trusted/check` `{path}` → `{trusted}`,
//!   `POST /api/trust` `{path}`;
//! - `GET /api/version`.
//!
//! Repositories and efforts (`docs/efforts-design.md` §8, step C2), over
//! `lexi_host::efforts`:
//! - `GET /api/repos` — the repositories you've opened (`code_repos` in
//!   config.json), most recent first, each `{path, name, branch, changes,
//!   trusted, efforts | error}`;
//! - `POST /api/repos/open` `{path}` — a folder in a git repository: its top
//!   is remembered and returned (with `trusted`); `POST /api/repos/forget`
//!   `{path}` — no longer listed;
//! - `POST /api/efforts/start` (the start spec, with `repo`),
//!   `/api/efforts/get` `{repo, name}`, `/api/efforts/shape` `{repo, name,
//!   spec}`, `/api/efforts/pick` `{repo, name, attempt}`,
//!   `/api/efforts/ship` `{repo, name, spec}` (`dry_run` to preview),
//!   `/api/efforts/budget` `{repo, name, usd}`, `/api/efforts/close` `{repo,
//!   name, keep}`, `/api/efforts/rm` `{repo, name}`.
//!
//! C3 (the rest of the effort view, and copy tasks):
//! - `POST /api/efforts/diff` `{repo, name, attempt?, against?}` — an
//!   attempt's changes file by file (`efforts::effort_diff`);
//! - `POST /api/efforts/check` `{repo, name}` — which check would run (a dry
//!   run; the check itself runs through [`effort_run`]);
//! - `POST /api/efforts/approve` `{repo, name}` — approve the design;
//! - `POST /api/efforts/use-branch` `{repo, name, branch}` — your branch is
//!   the result;
//! - `POST /api/tasks/diff` `{id, turn?}`, `POST /api/tasks/apply` `{id,
//!   turn?, dry_run}` — a copy task's changes, and putting them in your
//!   folder;
//! - `POST /api/open` `{path, with: files | editor}` — a worktree, a task's
//!   folder or a repository in your file manager or editor (`code_editor` in
//!   config.json: a command, default VS Code).
//!
//! C4 (settings):
//! - `GET /api/settings` — `{settings: {agents_parallel, agent_tasks_keep,
//!   agent_diff_chars, effort_check_timeout, code_editor, theme}, defaults,
//!   trusted}`; `POST /api/settings` `{patch}` — change them (`null` puts one
//!   back to its default), checked as `lexi config set` checks them;
//! - `POST /api/untrust` `{path}` — agents may no longer work in a folder;
//! - `GET /api/themes` — the themes (`themes.json` in the Lexi home, shared
//!   with the Studio) and the one chosen.
//!
//! C5: `POST /api/open-url` `{url}` — a web link from an answer, in your
//! browser (`ui-common/links.rs`; the shared UI marks such links).
//!
//! Finding repositories (the Open dialog's browser):
//! - `POST /api/folders` `{path?, hidden?}` — a folder's subfolders, each
//!   marked when it's a git repository: `{path, parent, home, repo,
//!   entries: [{name, path, repo}], truncated}` (default: your home folder);
//! - `GET /api/repos/found` — git repositories in the usual places (your home
//!   folder, ~/src, ~/code, ~/projects, ~/Developer, …, two levels down),
//!   `[{name, path, opened}]`.
//!
//! Tasks run through [`task_run`] / [`task_continue`], and an effort's
//! agents through [`effort_run`] (streamed).

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use lexi_host::{agents, efforts};

/// How many repositories the rail remembers.
const RECENT_REPOS: usize = 12;

fn text<'a>(body: &'a Value, key: &str) -> Result<&'a str, String> {
    body.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{key} is required"))
}

/// One plain call.
pub async fn handle(method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    let b = body.unwrap_or(Value::Null);
    let e = |e: lexi_host::HostError| e.to_string();
    match (method, path) {
        ("GET", "/api/version") => Ok(json!({ "version": env!("CARGO_PKG_VERSION") })),
        ("GET", "/api/agents") => agents::list_agents().await.map(Value::Array).map_err(e),
        ("GET", "/api/drivers") => agents::list_drivers().map(Value::Array).map_err(e),
        ("POST", "/api/agents/set") => agents::set_agent(text(&b, "name")?, &b["patch"]).map_err(e),
        ("GET", "/api/tasks") => agents::list_tasks().map(Value::Array).map_err(e),
        ("POST", "/api/tasks/get") => agents::get_task(text(&b, "id")?).map_err(e),
        ("POST", "/api/tasks/rm") => {
            let ids: Vec<String> = b["ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(String::from))
                .collect();
            agents::remove_tasks(&ids, None, false).map_err(e)
        }
        ("POST", "/api/tasks/file") => task_file(text(&b, "id")?, text(&b, "path")?),
        ("GET", "/api/trusted") => agents::trusted_folders().map(|v| json!(v)).map_err(e),
        ("POST", "/api/trusted/check") => agents::is_trusted(text(&b, "path")?)
            .map(|t| json!({ "trusted": t }))
            .map_err(e),
        ("POST", "/api/trust") => agents::trust_folder(text(&b, "path")?)
            .map(|v| json!(v))
            .map_err(e),
        ("GET", "/api/repos") => Ok(Value::Array(
            recent_repos().iter().map(|p| repo_entry(p)).collect(),
        )),
        ("POST", "/api/repos/open") => open_repo(text(&b, "path")?),
        ("POST", "/api/folders") => folders(b["path"].as_str(), b["hidden"] == true),
        ("GET", "/api/repos/found") => Ok(found_repos()),
        ("POST", "/api/repos/forget") => {
            let gone = text(&b, "path")?;
            let left: Vec<String> = recent_repos().into_iter().filter(|p| p != gone).collect();
            save_repos(&left)?;
            Ok(json!(left))
        }
        ("POST", "/api/efforts/start") => efforts::start_effort(&b).map_err(e),
        ("POST", "/api/efforts/get") => {
            efforts::get_effort(text(&b, "repo")?, b["name"].as_str()).map_err(e)
        }
        ("POST", "/api/efforts/shape") => {
            efforts::choose_shape(text(&b, "repo")?, b["name"].as_str(), &b["spec"]).map_err(e)
        }
        ("POST", "/api/efforts/pick") => {
            efforts::pick(text(&b, "repo")?, b["name"].as_str(), text(&b, "attempt")?).map_err(e)
        }
        ("POST", "/api/efforts/ship") => {
            efforts::ship(text(&b, "repo")?, b["name"].as_str(), &b["spec"]).map_err(e)
        }
        ("POST", "/api/efforts/budget") => {
            efforts::set_budget(text(&b, "repo")?, b["name"].as_str(), b["usd"].as_f64()).map_err(e)
        }
        ("POST", "/api/efforts/close") => {
            let keep: Vec<String> = b["keep"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(String::from))
                .collect();
            efforts::close_effort(text(&b, "repo")?, b["name"].as_str(), &keep).map_err(e)
        }
        ("POST", "/api/efforts/rm") => {
            efforts::remove_efforts(text(&b, "repo")?, &[text(&b, "name")?.to_string()]).map_err(e)
        }
        ("POST", "/api/efforts/diff") => efforts::effort_diff(
            text(&b, "repo")?,
            b["name"].as_str(),
            b["attempt"].as_str(),
            b["against"].as_str(),
        )
        .map_err(e),
        ("POST", "/api/efforts/check") => efforts::check_attempts(
            text(&b, "repo")?,
            b["name"].as_str(),
            &json!({ "dry_run": true }),
        )
        .await
        .map_err(e),
        ("POST", "/api/efforts/approve") => {
            efforts::approve_design(text(&b, "repo")?, b["name"].as_str()).map_err(e)
        }
        ("POST", "/api/efforts/use-branch") => {
            efforts::use_branch(text(&b, "repo")?, b["name"].as_str(), text(&b, "branch")?)
                .map_err(e)
        }
        ("POST", "/api/tasks/diff") => agents::task_diff(
            Some(text(&b, "id")?),
            b["turn"].as_u64().map(|n| n as usize),
        )
        .map_err(e),
        ("POST", "/api/tasks/apply") => agents::apply_task(
            Some(text(&b, "id")?),
            b["turn"].as_u64().map(|n| n as usize),
            b["dry_run"] == true,
        )
        .map_err(e),
        ("GET", "/api/settings") => settings(),
        ("POST", "/api/settings") => {
            change_settings(&b["patch"])?;
            settings()
        }
        ("POST", "/api/untrust") => agents::untrust_folder(text(&b, "path")?)
            .map(|v| json!(v))
            .map_err(e),
        ("GET", "/api/themes") => {
            let chosen = lexi_host::config::load_config()
                .ok()
                .and_then(|c| c.get("theme").and_then(Value::as_str).map(String::from));
            Ok(crate::themes::themes_in(
                &lexi_host::config::lexi_home(),
                chosen.as_deref(),
            ))
        }
        ("POST", "/api/open-url") => crate::links::open_url(text(&b, "url")?).map(|_| json!({})),
        ("POST", "/api/open") => open_path(text(&b, "path")?, b["with"].as_str() == Some("editor")),
        _ => Err(format!("no such call: {method} {path}")),
    }
}

/// `git -C dir args…`: its output, trimmed.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|e| format!("couldn't run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// `~/…` from your home folder.
fn expand(p: &str) -> PathBuf {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    if p == "~" {
        if let Some(h) = home {
            return PathBuf::from(h);
        }
    }
    match (p.strip_prefix("~/").or(p.strip_prefix("~\\")), home) {
        (Some(rest), Some(h)) => PathBuf::from(h).join(rest),
        _ => PathBuf::from(p),
    }
}

/// The repositories you've opened, most recent first.
fn recent_repos() -> Vec<String> {
    lexi_host::config::load_config()
        .ok()
        .and_then(|c| c.get("code_repos").and_then(Value::as_array).cloned())
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(String::from))
        .collect()
}

fn save_repos(list: &[String]) -> Result<(), String> {
    let mut m = serde_json::Map::new();
    m.insert("code_repos".into(), json!(list));
    lexi_host::config::set_config(&m)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Your home folder.
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// Whether `dir` is the top of a git repository (or a worktree's: `.git` is
/// then a file).
fn is_repo(dir: &Path) -> bool {
    dir.join(".git").exists()
}

/// At most this many subfolders are listed.
const FOLDERS_MAX: usize = 1000;

/// A folder's subfolders, for browsing to a repository: `{path, parent,
/// home, repo, entries: [{name, path, repo}], truncated}`, sorted by name;
/// hidden ones (`.name`) only with `hidden`.
fn folders(path: Option<&str>, hidden: bool) -> Result<Value, String> {
    let home = home_dir();
    let dir = match path.map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => expand(p),
        None => home.clone().ok_or("there's no home folder")?,
    };
    let dir = std::fs::canonicalize(&dir).map_err(|_| format!("{} isn't there", dir.display()))?;
    if !dir.is_dir() {
        return Err(format!("{} isn't a folder", dir.display()));
    }
    let shown = |p: &Path| p.to_string_lossy().trim_start_matches(r"\\?\").to_string();
    let mut entries: Vec<(String, PathBuf)> = std::fs::read_dir(&dir)
        .map_err(|e| format!("couldn't read {}: {e}", dir.display()))?
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
        .filter(|(name, _)| hidden || !name.starts_with('.'))
        .collect();
    entries.sort_by_key(|(name, _)| name.to_lowercase());
    let truncated = entries.len() > FOLDERS_MAX;
    entries.truncate(FOLDERS_MAX);
    Ok(json!({
        "path": shown(&dir),
        "parent": dir.parent().map(shown),
        "home": home.as_deref().map(shown),
        "repo": is_repo(&dir),
        "entries": entries
            .iter()
            .map(|(name, p)| json!({ "name": name, "path": shown(p), "repo": is_repo(p) }))
            .collect::<Vec<_>>(),
        "truncated": truncated,
    }))
}

/// Where repositories usually are, under your home folder.
const REPO_PLACES: &[&str] = &[
    "",
    "src",
    "code",
    "projects",
    "Projects",
    "dev",
    "Developer",
    "git",
    "repos",
    "work",
    "workspace",
    "GitHub",
    "Documents/GitHub",
    "Documents/Projects",
    "Documents/code",
];
/// At most this many repositories are found.
const FOUND_MAX: usize = 60;

/// Git repositories in the usual places: each place's subfolders that are
/// repositories, and theirs one level further down (an organisation's
/// folder); `{name, path, opened}`, sorted by name.
fn found_repos() -> Value {
    let Some(home) = home_dir() else {
        return json!([]);
    };
    let opened = recent_repos();
    let mut found: Vec<PathBuf> = Vec::new();
    let subdirs = |d: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(d)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.is_dir()
                            && !p
                                .file_name()
                                .is_some_and(|n| n.to_string_lossy().starts_with('.'))
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    'places: for place in REPO_PLACES {
        let base = if place.is_empty() {
            home.clone()
        } else {
            home.join(place)
        };
        if !base.is_dir() {
            continue;
        }
        for d in subdirs(&base) {
            if found.len() >= FOUND_MAX {
                break 'places;
            }
            if is_repo(&d) {
                found.push(d);
            } else if !place.is_empty() {
                // One more level, under a place made for code (not ~ itself).
                for dd in subdirs(&d) {
                    if is_repo(&dd) && found.len() < FOUND_MAX {
                        found.push(dd);
                    }
                }
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut list: Vec<Value> = found
        .into_iter()
        .filter_map(|p| std::fs::canonicalize(&p).ok())
        .filter(|p| seen.insert(p.clone()))
        .map(|p| {
            let path = p.to_string_lossy().trim_start_matches(r"\\?\").to_string();
            json!({
                "name": p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                "path": path,
                "opened": opened.contains(&path),
            })
        })
        .collect();
    list.sort_by_key(|v| v["name"].as_str().unwrap_or_default().to_lowercase());
    Value::Array(list)
}

/// Open a folder in a git repository: its top is put first in the recent
/// list. `{path, name, branch, changes, trusted, efforts}`.
fn open_repo(path: &str) -> Result<Value, String> {
    let p = expand(path.trim());
    if !p.is_dir() {
        return Err(format!("{} isn't a folder", p.display()));
    }
    let top = git(&p, &["rev-parse", "--show-toplevel"]).map_err(|_| {
        format!(
            "{} isn't in a git repository: Lexi Code works on one",
            p.display()
        )
    })?;
    let top = std::fs::canonicalize(&top)
        .map(|t| t.to_string_lossy().trim_start_matches(r"\\?\").to_string())
        .unwrap_or(top);
    let mut list: Vec<String> = recent_repos().into_iter().filter(|r| *r != top).collect();
    list.insert(0, top.clone());
    list.truncate(RECENT_REPOS);
    save_repos(&list)?;
    Ok(repo_entry(&top))
}

/// A repository for the rail: its name, your working copy's branch and how
/// many files are changed there (read-only), whether agents may work in it,
/// and its efforts.
fn repo_entry(top: &str) -> Value {
    let p = Path::new(top);
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| top.to_string());
    if !p.is_dir() {
        return json!({ "path": top, "name": name, "error": "it's not there any more" });
    }
    let branch = git(p, &["symbolic-ref", "-q", "--short", "HEAD"]).unwrap_or_default();
    let changes = git(p, &["status", "--porcelain"])
        .map(|s| s.lines().filter(|l| !l.is_empty()).count())
        .unwrap_or(0);
    let mut out = json!({
        "path": top,
        "name": name,
        "branch": branch,
        "changes": changes,
        "trusted": agents::is_trusted(top).unwrap_or(false),
    });
    match efforts::list_efforts(top) {
        Ok(list) => out["efforts"] = Value::Array(list),
        Err(e) => out["error"] = Value::from(e.to_string()),
    }
    out
}

/// Run a step of an effort, each agent event sent as JSON (with `who`: the
/// attempt or role, e.g. `codex`, `claude-code triaging`) through `emit`:
/// `req` is `{repo, name, what, prompt?, agent?, spec?}` — `what` is
/// `triage` (`agent`: who sizes it), `implement`, `continue` (`prompt`;
/// `agent`: one attempt, else all), `design` (`spec`: `{message, agents,
/// editor, edit}`), `check` (`spec`: `{command?, agent?}`), `review`
/// (`spec`: `{agents?, reviewer?, address?}`), `judge` (`spec`: `{judge}`),
/// `synthesize` (`spec`: `{by?, from?}`) or `round` (`spec`: `{prompt?,
/// comments?, compete?, agents?}`). Returns the effort.
pub async fn effort_run(req: Value, emit: impl Fn(Value)) -> Result<Value, String> {
    let repo = req["repo"].as_str().unwrap_or(".").to_string();
    let name = req["name"].as_str().map(String::from);
    let agent = req["agent"]
        .as_str()
        .filter(|a| !a.is_empty())
        .map(String::from);
    let on = |who: &str, ev: agents::AgentEvent| {
        let mut v = ev.to_value();
        v["who"] = Value::from(who);
        emit(v);
    };
    let r = match req["what"].as_str().unwrap_or_default() {
        "triage" => efforts::triage(&repo, name.as_deref(), &json!({ "agent": agent }), on).await,
        "implement" => efforts::implement(&repo, name.as_deref(), on).await,
        "continue" => {
            let prompt = req["prompt"].as_str().unwrap_or_default();
            efforts::continue_attempt(&repo, name.as_deref(), agent.as_deref(), prompt, on).await
        }
        "design" => efforts::design_turn(&repo, name.as_deref(), &req["spec"], on).await,
        "review" => efforts::cross_review(&repo, name.as_deref(), &req["spec"], on).await,
        "synthesize" => efforts::synthesize(&repo, name.as_deref(), &req["spec"], on).await,
        "round" => efforts::next_round(&repo, name.as_deref(), &req["spec"], on).await,
        "check" => match efforts::check_attempts(&repo, name.as_deref(), &req["spec"]).await {
            Ok(_) => efforts::get_effort(&repo, name.as_deref()),
            Err(e) => Err(e),
        },
        "judge" => {
            let judge = req["spec"]["judge"]
                .as_str()
                .filter(|j| !j.trim().is_empty());
            match efforts::judge_effort(&repo, name.as_deref(), judge).await {
                Ok(_) => efforts::get_effort(&repo, name.as_deref()),
                Err(e) => Err(e),
            }
        }
        other => return Err(format!("no such step: {other:?}")),
    };
    r.map_err(|e| e.to_string())
}

/// The settings Lexi Code shows (config.json, shared with the CLI and the
/// Studio).
const SETTINGS: &[&str] = &[
    "agents_parallel",
    "agent_tasks_keep",
    "agent_diff_chars",
    "effort_check_timeout",
    "code_editor",
    "theme",
];

/// `{settings, defaults, trusted}`: each setting's value (its default when
/// it isn't set), the defaults, and the folders agents may work in.
fn settings() -> Result<Value, String> {
    let all = lexi_host::admin::settings().map_err(|e| e.to_string())?;
    let values: serde_json::Map<String, Value> = SETTINGS
        .iter()
        .map(|k| (k.to_string(), all.get(*k).cloned().unwrap_or(Value::Null)))
        .collect();
    let defaults = json!({
        "agents_parallel": agents::DEFAULT_AGENTS_PARALLEL,
        "agent_tasks_keep": agents::DEFAULT_AGENT_TASKS_KEEP,
        "agent_diff_chars": agents::DEFAULT_AGENT_DIFF_CHARS,
        "effort_check_timeout": efforts::DEFAULT_CHECK_TIMEOUT,
    });
    Ok(json!({
        "settings": values,
        "defaults": defaults,
        "trusted": agents::trusted_folders().map_err(|e| e.to_string())?,
    }))
}

/// Change settings: `patch` is `{name: value | null}` (null: back to the
/// default). Only [`SETTINGS`]; the numbers are checked by `set_config`.
fn change_settings(patch: &Value) -> Result<(), String> {
    let Some(patch) = patch.as_object() else {
        return Err("patch is an object of settings".into());
    };
    let mut set = serde_json::Map::new();
    for (k, v) in patch {
        if !SETTINGS.contains(&k.as_str()) {
            return Err(format!("{k} isn't a setting Lexi Code changes"));
        }
        let empty = v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty());
        if empty {
            lexi_host::config::delete_config(k).map_err(|e| e.to_string())?;
        } else {
            set.insert(k.clone(), v.clone());
        }
    }
    if !set.is_empty() {
        lexi_host::config::set_config(&set).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Whether `path` is one Lexi Code may open: in a repository you've opened
/// (its worktrees are inside its `.git`), a folder agents may work in, or a
/// task's own folder.
fn may_open(path: &Path) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    let Some(p) = real(path) else {
        return false;
    };
    let tasks = lexi_host::config::lexi_home().join("agents").join("tasks");
    recent_repos()
        .iter()
        .map(PathBuf::from)
        .chain(
            agents::trusted_folders()
                .unwrap_or_default()
                .iter()
                .map(PathBuf::from),
        )
        .chain(std::iter::once(tasks))
        .filter_map(|r| real(&r))
        .any(|r| p.starts_with(r))
}

/// Open a folder or file in your file manager (`with_editor` false) or
/// your editor: `code_editor` in config.json (a command, a string or a
/// list, given the path last), else VS Code.
fn open_path(path: &str, with_editor: bool) -> Result<Value, String> {
    let p = expand(path);
    if !p.exists() {
        return Err(format!("{} isn't there any more", p.display()));
    }
    if !may_open(&p) {
        return Err(format!(
            "{} isn't in a repository you've opened or a task's folder",
            p.display()
        ));
    }
    let mut argv: Vec<String> = if with_editor {
        match lexi_host::config::load_config()
            .ok()
            .and_then(|c| c.get("code_editor").cloned())
        {
            Some(Value::String(s)) if !s.trim().is_empty() => {
                s.split_whitespace().map(String::from).collect()
            }
            Some(Value::Array(a)) if !a.is_empty() => a
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect(),
            _ if cfg!(target_os = "macos") => {
                vec!["open".into(), "-b".into(), "com.microsoft.VSCode".into()]
            }
            _ => vec!["code".into()],
        }
    } else if cfg!(target_os = "macos") {
        if p.is_dir() {
            vec!["open".into()]
        } else {
            vec!["open".into(), "-R".into()]
        }
    } else if cfg!(windows) {
        vec!["explorer".into()]
    } else {
        vec!["xdg-open".into()]
    };
    argv.push(p.to_string_lossy().to_string());
    let mut cmd = std::process::Command::new(&argv[0]);
    cmd.args(&argv[1..]).stdin(std::process::Stdio::null());
    // macOS's `open` returns at once, and says when there's no such app.
    if argv[0] == "open" {
        let out = cmd.output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if with_editor {
                format!("couldn't open your editor ({why}). Set code_editor in config.json, e.g. \"cursor\" or [\"open\", \"-a\", \"Zed\"]")
            } else {
                format!("couldn't open {}: {why}", p.display())
            });
        }
        return Ok(json!({ "opened": p.to_string_lossy(), "editor": with_editor }));
    }
    cmd.stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| {
            if with_editor {
                format!(
                    "couldn't start your editor ({}): {e}. Set code_editor in config.json, e.g. \"cursor\" or [\"open\", \"-a\", \"Zed\"]",
                    argv[0]
                )
            } else {
                format!("couldn't open {}: {e}", p.display())
            }
        })?;
    Ok(json!({ "opened": p.to_string_lossy(), "editor": with_editor }))
}

/// A file of task `id` (one it made, in its folder of files): only files
/// inside that task's folder are served.
fn task_file(id: &str, path: &str) -> Result<Value, String> {
    use base64::prelude::*;
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(format!("invalid task id {id:?}"));
    }
    let dir = lexi_host::config::lexi_home()
        .join("agents")
        .join("tasks")
        .join(id);
    let dir = std::fs::canonicalize(&dir).map_err(|_| format!("no task {id:?}"))?;
    let file = std::fs::canonicalize(path).map_err(|_| format!("{path} is gone"))?;
    if !file.starts_with(&dir) {
        return Err("that file isn't one of this task's".into());
    }
    let ext = file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let media = match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "svg" => Some("image/svg+xml"),
        _ => None,
    };
    match media {
        Some(m) => {
            let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
            Ok(json!({
                "path": path,
                "data_url": format!("data:{m};base64,{}", BASE64_STANDARD.encode(bytes)),
            }))
        }
        None => {
            let size = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
            Ok(json!({ "path": path, "size": size }))
        }
    }
}

/// Start a task (`spec` as `lexi_host::agents::run_task` takes it), each
/// event sent as JSON through `emit`; the task.
pub async fn task_run(spec: Value, emit: impl Fn(Value)) -> Result<Value, String> {
    agents::run_task(&spec, |ev| emit(ev.to_value()))
        .await
        .map_err(|e| e.to_string())
}

/// Another turn of task `id`.
pub async fn task_continue(
    id: String,
    prompt: String,
    emit: impl Fn(Value),
) -> Result<Value, String> {
    agents::continue_task(Some(&id), &prompt, |ev| emit(ev.to_value()))
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::Path;
    use std::sync::Mutex;

    use serde_json::{json, Value};

    /// Tests that set `LEXI_HOME` take turns.
    pub(crate) static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    fn fixture(name: &str) -> String {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../lexi-cli-rs/tests/fixtures")
            .join(name)
            .to_string_lossy()
            .replace('\\', "/")
    }

    /// A home whose claude-code and claude-code-acp run the fake agents.
    fn home() -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        std::env::set_var("LEXI_HOME", home.path());
        std::env::set_var("LEXI_KEY_STORE", "file");
        lexi_host::ensure_home().unwrap();
        let py = if cfg!(windows) { "python" } else { "python3" };
        std::fs::create_dir_all(home.path().join("agents")).unwrap();
        std::fs::write(
            home.path().join("agents/agents.yaml"),
            format!(
                "agents:\n  claude-code:\n    command: ['{py}', '{}']\n  claude-code-acp:\n    command: ['{py}', '{}']\n  codex:\n    command: ['{py}', '{}']\n",
                fixture("fake_claude.py"),
                fixture("fake_acp.py"),
                fixture("fake_codex.py")
            ),
        )
        .unwrap();
        home
    }

    /// A task streams its start, steps and text, then is listed and kept; a
    /// picture it made is served, a file elsewhere isn't.
    #[tokio::test]
    async fn a_task_streams_its_events_and_its_files_are_served() {
        let _env = ENV_LOCK.lock().await;
        let _home = home();
        let events = Mutex::new(Vec::<Value>::new());
        let task = super::task_run(
            json!({ "agent": "claude-code-acp", "prompt": "Draw\nWRITE chart.svg <svg/>\nRUN rm -rf x" }),
            |v| events.lock().unwrap().push(v),
        )
        .await
        .unwrap();
        let evs = events.into_inner().unwrap();
        let kinds: Vec<&str> = evs.iter().filter_map(|e| e["event"].as_str()).collect();
        assert_eq!(kinds[0], "started", "{kinds:?}");
        assert_eq!(evs[0]["task"], task["id"]);
        for k in ["delta", "step", "tool", "refused"] {
            assert!(kinds.contains(&k), "{k}: {kinds:?}");
        }
        let turn = &task["turns"][0];
        let tl = turn["timeline"].as_array().unwrap();
        assert!(
            tl.iter()
                .any(|e| e["label"] == "Read README.md" && e["status"] == "completed"),
            "{tl:?}"
        );
        assert!(tl.iter().any(|e| e["refused"].is_string()), "{tl:?}");

        let list = super::handle("GET", "/api/tasks", None).await.unwrap();
        assert_eq!(list[0]["id"], task["id"]);
        let id = task["id"].as_str().unwrap();
        let svg = turn["files"][0]["path"].as_str().unwrap();
        let f = super::handle(
            "POST",
            "/api/tasks/file",
            Some(json!({ "id": id, "path": svg })),
        )
        .await
        .unwrap();
        assert!(f["data_url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/svg+xml;base64,"));
        let outside = super::handle(
            "POST",
            "/api/tasks/file",
            Some(json!({ "id": id, "path": fixture("fake_acp.py") })),
        )
        .await;
        assert!(outside.unwrap_err().contains("isn't one of this task's"));

        // Continue: the second turn, streamed the same way.
        let events = Mutex::new(Vec::<Value>::new());
        let task = super::task_continue(id.to_string(), "Again".into(), |v| {
            events.lock().unwrap().push(v)
        })
        .await
        .unwrap();
        assert_eq!(task["turns"].as_array().unwrap().len(), 2);
        assert_eq!(events.into_inner().unwrap()[0]["turn"], 2);
    }

    /// Agents: listed with their checks, changed; folders: trusted on request.
    #[tokio::test]
    async fn agents_are_listed_and_changed_and_folders_trusted() {
        let _env = ENV_LOCK.lock().await;
        let _home = home();
        let list = super::handle("GET", "/api/agents", None).await.unwrap();
        assert!(list
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["name"] == "claude-code"));
        let a = super::handle(
            "POST",
            "/api/agents/set",
            Some(json!({ "name": "claude-code", "patch": { "model": "opus" } })),
        )
        .await
        .unwrap();
        assert_eq!(a["model"], "opus");
        let drivers = super::handle("GET", "/api/drivers", None).await.unwrap();
        assert!(drivers[0]["settings"].is_object());

        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().to_string_lossy().to_string();
        let check = |v: Value| v["trusted"].as_bool().unwrap();
        assert!(!check(
            super::handle("POST", "/api/trusted/check", Some(json!({ "path": p })))
                .await
                .unwrap()
        ));
        super::handle("POST", "/api/trust", Some(json!({ "path": p })))
            .await
            .unwrap();
        assert!(check(
            super::handle("POST", "/api/trusted/check", Some(json!({ "path": p })))
                .await
                .unwrap()
        ));
        assert!(super::handle("GET", "/api/nope", None).await.is_err());
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let o = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    /// Repositories: opened (and remembered), trusted, forgotten; an effort
    /// in one: started, its agents run with each event saying whose it is,
    /// triaged, previewed for shipping, closed.
    #[tokio::test]
    async fn repositories_are_opened_and_efforts_run_in_them() {
        let _env = ENV_LOCK.lock().await;
        let _home = home();
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("app");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("README.md"), "# App\n").unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "You"),
            ("user.email", "you@example.com"),
            ("core.autocrlf", "false"),
        ] {
            git(&repo, &["config", k, v]);
        }
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "start"]);

        // A folder inside it opens the repository.
        let sub = repo.join("src").to_string_lossy().to_string();
        let r = super::handle("POST", "/api/repos/open", Some(json!({ "path": sub })))
            .await
            .unwrap();
        let top = r["path"].as_str().unwrap().to_string();
        assert_eq!(
            std::fs::canonicalize(&top).unwrap(),
            std::fs::canonicalize(&repo).unwrap()
        );
        assert_eq!(
            (&r["name"], &r["branch"], &r["trusted"]),
            (&json!("app"), &json!("main"), &json!(false))
        );
        assert_eq!(r["efforts"], json!([]));
        let not_git = tempfile::tempdir().unwrap();
        let err = super::handle(
            "POST",
            "/api/repos/open",
            Some(json!({ "path": not_git.path().to_string_lossy() })),
        )
        .await
        .unwrap_err();
        assert!(err.contains("isn't in a git repository"), "{err}");
        super::handle("POST", "/api/trust", Some(json!({ "path": top })))
            .await
            .unwrap();

        // An effort: its agent's events say whose they are.
        let e = super::handle(
            "POST",
            "/api/efforts/start",
            Some(json!({ "repo": top, "goal": "Add notes\nWRITE notes.txt hi", "agent": "claude-code" })),
        )
        .await
        .unwrap();
        let name = e["name"].as_str().unwrap().to_string();
        let events = Mutex::new(Vec::<Value>::new());
        let e = super::effort_run(
            json!({ "repo": top, "name": name, "what": "implement" }),
            |v| events.lock().unwrap().push(v),
        )
        .await
        .unwrap();
        let evs = events.into_inner().unwrap();
        assert!(
            evs.iter()
                .any(|v| v["event"] == "started" && v["who"] == "claude-code"),
            "{evs:?}"
        );
        assert_eq!(e["attempts"][0]["commits"], 1, "{e}");
        assert_eq!(
            git(&repo, &["status", "--porcelain"]),
            "",
            "your working copy is untouched"
        );

        // The ship's preview: nothing leaves the machine.
        let plan = super::handle(
            "POST",
            "/api/efforts/ship",
            Some(json!({ "repo": top, "name": name, "spec": { "dry_run": true } })),
        )
        .await
        .unwrap();
        assert_eq!(
            (&plan["branch"], &plan["pr"], &plan["dry_run"]),
            (&json!("add-notes"), &json!("new"), &json!(true))
        );

        // A triage: the triaging agent's events, then its recommendation.
        let t = super::handle(
            "POST",
            "/api/efforts/start",
            Some(json!({ "repo": top, "goal": "Tweak MEDIUM", "triage": true })),
        )
        .await
        .unwrap();
        let tname = t["name"].as_str().unwrap().to_string();
        let events = Mutex::new(Vec::<Value>::new());
        let t = super::effort_run(
            json!({ "repo": top, "name": tname, "what": "triage" }),
            |v| events.lock().unwrap().push(v),
        )
        .await
        .unwrap();
        assert_eq!(
            t["triage"]["recommendation"]["shape"], "solo_review",
            "{}",
            t["triage"]
        );
        assert!(events
            .into_inner()
            .unwrap()
            .iter()
            .any(|v| v["who"] == "claude-code triaging"));

        // The rail lists both; closing and forgetting.
        let list = super::handle("GET", "/api/repos", None).await.unwrap();
        assert_eq!(list[0]["efforts"].as_array().unwrap().len(), 2, "{list}");
        let c = super::handle(
            "POST",
            "/api/efforts/close",
            Some(json!({ "repo": top, "name": name })),
        )
        .await
        .unwrap();
        assert_eq!(c["status"], "closed");
        let left = super::handle("POST", "/api/repos/forget", Some(json!({ "path": top })))
            .await
            .unwrap();
        assert_eq!(left, json!([]));
        assert!(super::effort_run(
            json!({ "repo": top, "name": tname, "what": "nope" }),
            |_| {}
        )
        .await
        .is_err());
    }

    /// A repository of yours with one commit, opened and trusted: its top.
    async fn opened_repo(dir: &Path) -> String {
        let repo = dir.join("app");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(repo.join("README.md"), "# App\n").unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "You"),
            ("user.email", "you@example.com"),
            ("core.autocrlf", "false"),
            ("commit.gpgsign", "false"),
        ] {
            git(&repo, &["config", k, v]);
        }
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "start"]);
        let r = super::handle(
            "POST",
            "/api/repos/open",
            Some(json!({ "path": repo.to_string_lossy() })),
        )
        .await
        .unwrap();
        let top = r["path"].as_str().unwrap().to_string();
        super::handle("POST", "/api/trust", Some(json!({ "path": top })))
            .await
            .unwrap();
        top
    }

    async fn call(path: &str, body: Value) -> Result<Value, String> {
        super::handle("POST", path, Some(body)).await
    }

    async fn step(top: &str, name: &str, what: &str, spec: Value) -> Result<Value, String> {
        super::effort_run(
            json!({ "repo": top, "name": name, "what": what, "spec": spec }),
            |_| {},
        )
        .await
    }

    /// C3: competing attempts' diffs (against the base, against each
    /// other), the check, reviews, a synthesis and your own branch; a
    /// design discussed and approved; a copy task's changes and Apply; and
    /// Open refuses folders that aren't yours to show.
    #[tokio::test]
    async fn attempts_are_compared_and_converged_and_a_design_approved() {
        let _env = ENV_LOCK.lock().await;
        let _home = home();
        let dir = tempfile::tempdir().unwrap();
        let top = opened_repo(dir.path()).await;
        let repo = Path::new(&top);

        let e = call(
            "/api/efforts/start",
            json!({ "repo": top, "goal": "Add a\nWRITE a.txt one", "agents": ["claude-code", "codex"] }),
        )
        .await
        .unwrap();
        let name = e["name"].as_str().unwrap().to_string();
        step(&top, &name, "implement", json!({})).await.unwrap();

        // Diffs, file by file.
        let d = call(
            "/api/efforts/diff",
            json!({ "repo": top, "name": name, "attempt": "claude-code" }),
        )
        .await
        .unwrap();
        assert_eq!(
            (&d["files"][0]["path"], &d["files"][0]["status"]),
            (&json!("a.txt"), &json!("added")),
            "{d}"
        );
        let d = call(
            "/api/efforts/diff",
            json!({ "repo": top, "name": name, "attempt": "codex", "against": "claude-code" }),
        )
        .await
        .unwrap();
        let patch = d["files"][0]["patch"].as_str().unwrap();
        assert!(
            patch.contains("-one (claude)") && patch.contains("+one (codex)"),
            "{d}"
        );

        // The check: nothing to find, so the dry run says so; given, it runs.
        let err = call("/api/efforts/check", json!({ "repo": top, "name": name }))
            .await
            .unwrap_err();
        assert!(err.contains("there's no check"), "{err}");
        let py = if cfg!(windows) { "python" } else { "python3" };
        let e = step(
            &top,
            &name,
            "check",
            json!({ "command": format!("{py} -c \"print('ok')\"") }),
        )
        .await
        .unwrap();
        for a in e["attempts"].as_array().unwrap() {
            assert_eq!(a["check"]["status"], "pass", "{a}");
        }
        let plan = call("/api/efforts/check", json!({ "repo": top, "name": name }))
            .await
            .unwrap();
        assert_eq!(plan["source"], "remembered");

        // Reviews, each of the other; the judge needs a model named.
        let e = step(&top, &name, "review", json!({})).await.unwrap();
        assert_eq!(
            e["reviews"].as_array().unwrap().len(),
            2,
            "{}",
            e["reviews"]
        );
        let err = step(&top, &name, "judge", json!({ "judge": "" }))
            .await
            .unwrap_err();
        assert!(err.contains("name a judge"), "{err}");

        // A synthesis is another attempt; your branch can be the result.
        let e = step(
            &top,
            &name,
            "synthesize",
            json!({ "from": "claude-code", "by": "claude-code" }),
        )
        .await
        .unwrap();
        assert!(
            e["attempts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["id"] == "synth"),
            "{e}"
        );
        git(repo, &["branch", "mine", &format!("lexi/{name}/codex")]);
        let e = call(
            "/api/efforts/use-branch",
            json!({ "repo": top, "name": name, "branch": "mine" }),
        )
        .await
        .unwrap();
        assert_eq!(e["result"]["branch"], "mine", "{}", e["result"]);

        // A design: triage says it needs one; the agents discuss it, the
        // editor writes the doc, and it's approved.
        let t = call(
            "/api/efforts/start",
            json!({ "repo": top, "goal": "Rework BIG DESIGN\nWRITE b.txt two", "triage": true }),
        )
        .await
        .unwrap();
        let tname = t["name"].as_str().unwrap().to_string();
        let t = step(&top, &tname, "triage", json!({})).await.unwrap();
        assert_eq!(
            t["triage"]["verdict"]["design"], "needed",
            "{}",
            t["triage"]
        );
        call(
            "/api/efforts/shape",
            json!({ "repo": top, "name": tname, "spec": {} }),
        )
        .await
        .unwrap();
        let doc = format!("docs/design/{tname}.md");
        let t = step(
            &top,
            &tname,
            "design",
            json!({ "message": format!("Two passes.\nWRITE {doc} Plan: two passes") }),
        )
        .await
        .unwrap();
        assert_eq!(t["design"]["written"], true, "{}", t["design"]);
        assert!(t["design"]["thread"].as_array().unwrap().len() >= 3);
        let t = call(
            "/api/efforts/approve",
            json!({ "repo": top, "name": tname }),
        )
        .await
        .unwrap();
        assert!(
            t["design"]["approved"]["commit"].is_string(),
            "{}",
            t["design"]
        );

        // A copy task: its changes, file by file, and Apply's dry run.
        let task = super::task_run(
            json!({ "agent": "claude-code", "prompt": "Notes\nWRITE notes.txt hi", "folder": top, "access": "copy" }),
            |_| {},
        )
        .await
        .unwrap();
        let id = task["id"].as_str().unwrap();
        let d = call("/api/tasks/diff", json!({ "id": id })).await.unwrap();
        assert_eq!(d["files"][0]["path"], "notes.txt", "{d}");
        let d = call("/api/tasks/diff", json!({ "id": id, "turn": 1 }))
            .await
            .unwrap();
        assert_eq!(d["turn"], 1);
        let plan = call("/api/tasks/apply", json!({ "id": id, "dry_run": true }))
            .await
            .unwrap();
        assert_eq!(
            (&plan["applied"], &plan["files"]),
            (&json!(false), &json!(1))
        );
        assert!(!repo.join("notes.txt").exists());

        // Open shows only what's yours to show (nothing is opened here).
        let elsewhere = tempfile::tempdir().unwrap();
        let err = call(
            "/api/open",
            json!({ "path": elsewhere.path().to_string_lossy(), "with": "files" }),
        )
        .await
        .unwrap_err();
        assert!(err.contains("isn't in a repository you've opened"), "{err}");
        assert!(super::may_open(repo));
        assert!(super::may_open(Path::new(
            task["folder"]["worktree"].as_str().unwrap()
        )));
    }

    /// Settings: shown with their defaults, changed (checked), put back;
    /// a folder untrusted; the themes, shared with the Studio.
    #[tokio::test]
    async fn settings_are_changed_and_put_back_and_themes_load() {
        let _env = ENV_LOCK.lock().await;
        let home = home();
        let s = super::handle("GET", "/api/settings", None).await.unwrap();
        assert_eq!(s["settings"]["agents_parallel"], 2, "{s}");
        assert_eq!(s["defaults"]["effort_check_timeout"], 1800);
        let s = call(
            "/api/settings",
            json!({ "patch": { "agents_parallel": 3, "code_editor": "cursor", "effort_check_timeout": 60 } }),
        )
        .await
        .unwrap();
        assert_eq!(
            (
                &s["settings"]["agents_parallel"],
                &s["settings"]["code_editor"]
            ),
            (&json!(3), &json!("cursor"))
        );
        let err = call(
            "/api/settings",
            json!({ "patch": { "agents_parallel": 0 } }),
        )
        .await
        .unwrap_err();
        assert!(err.contains("from 1"), "{err}");
        let err = call("/api/settings", json!({ "patch": { "key_store": "file" } }))
            .await
            .unwrap_err();
        assert!(err.contains("isn't a setting"), "{err}");
        let s = call(
            "/api/settings",
            json!({ "patch": { "agents_parallel": null, "code_editor": "" } }),
        )
        .await
        .unwrap();
        assert_eq!(s["settings"]["agents_parallel"], 2);
        assert_eq!(s["settings"]["code_editor"], Value::Null);
        assert_eq!(s["settings"]["effort_check_timeout"], 60);

        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().to_string_lossy().to_string();
        super::handle("POST", "/api/trust", Some(json!({ "path": p })))
            .await
            .unwrap();
        let s = super::handle("GET", "/api/settings", None).await.unwrap();
        assert_eq!(s["trusted"].as_array().unwrap().len(), 1);
        let left = call("/api/untrust", json!({ "path": p })).await.unwrap();
        assert_eq!(left, json!([]));

        // The themes: seeded into the Lexi home; the choice is config.json's.
        let t = super::handle("GET", "/api/themes", None).await.unwrap();
        assert!(home.path().join("themes.json").exists());
        assert_eq!(t["selected"], t["default"]);
        call(
            "/api/settings",
            json!({ "patch": { "theme": "nvidia-light" } }),
        )
        .await
        .unwrap();
        let t = super::handle("GET", "/api/themes", None).await.unwrap();
        assert_eq!(t["selected"], "nvidia-light");
    }

    /// The Open dialog's browser: a folder's subfolders, repositories
    /// marked, hidden ones on request; and repositories found in the usual
    /// places (two levels down under ~/src), the opened ones marked.
    #[tokio::test]
    async fn folders_are_browsed_and_repositories_found() {
        let _env = ENV_LOCK.lock().await;
        let _home = home();
        let me = tempfile::tempdir().unwrap();
        let h = me.path();
        for d in ["src/app", "src/org/lib", "notes", ".hidden", "loose"] {
            std::fs::create_dir_all(h.join(d)).unwrap();
        }
        for repo in ["src/app", "src/org/lib", "loose"] {
            git(&h.join(repo), &["init", "-q"]);
        }
        let old_home = std::env::var_os("HOME");
        std::env::set_var("HOME", h);

        let d = super::handle("POST", "/api/folders", Some(json!({})))
            .await
            .unwrap();
        let names: Vec<&str> = d["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["loose", "notes", "src"], "{d}");
        assert_eq!(d["entries"][0]["repo"], true);
        assert_eq!(d["entries"][1]["repo"], false);
        let src = d["entries"][2]["path"].as_str().unwrap().to_string();
        let d = call("/api/folders", json!({ "path": src })).await.unwrap();
        assert_eq!(
            (&d["entries"][0]["name"], &d["entries"][0]["repo"]),
            (&json!("app"), &json!(true))
        );
        assert!(d["parent"].is_string());
        let d = call("/api/folders", json!({ "path": "~", "hidden": true }))
            .await
            .unwrap();
        assert_eq!(d["entries"][0]["name"], ".hidden", "{d}");
        assert!(call(
            "/api/folders",
            json!({ "path": h.join("nope").to_string_lossy() })
        )
        .await
        .is_err());

        // Found: ~/loose (a place's own repository), ~/src/app, and
        // ~/src/org/lib one level further down.
        let app = h.join("src/app").to_string_lossy().to_string();
        super::handle("POST", "/api/repos/open", Some(json!({ "path": app })))
            .await
            .unwrap();
        let found = super::handle("GET", "/api/repos/found", None)
            .await
            .unwrap();
        let got: Vec<(&str, bool)> = found
            .as_array()
            .unwrap()
            .iter()
            .map(|r| (r["name"].as_str().unwrap(), r["opened"] == true))
            .collect();
        assert_eq!(
            got,
            [("app", true), ("lib", false), ("loose", false)],
            "{found}"
        );

        match old_home {
            Some(v) => std::env::set_var("HOME", v),
            None => std::env::remove_var("HOME"),
        }
    }

    /// Every local file the page loads (scripts, stylesheets, images) is in
    /// the frontend folder — the shared ones (`common/`) copied there by
    /// build.rs from ui-common/web.
    #[test]
    fn the_page_loads_only_files_that_are_there() {
        let html = include_str!("../frontend/index.html");
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("frontend");
        let mut missing = Vec::new();
        for pre in ["src=\"", "href=\""] {
            for part in html.split(pre).skip(1) {
                let src = &part[..part.find('"').unwrap_or(0)];
                let dynamic = src.contains("${") || src.contains(':') || src.is_empty();
                if !dynamic && !dir.join(src).is_file() {
                    missing.push(src.to_string());
                }
            }
        }
        assert!(
            missing.is_empty(),
            "files the page loads but frontend/ lacks: {missing:?}"
        );
        assert!(html.contains("common/lexi-ui.js") && html.contains("common/lexi-ui.css"));
    }

    /// A link from an answer opens in the browser only when it's a web link.
    #[tokio::test]
    async fn only_web_links_are_opened() {
        for url in ["file:///etc/passwd", "javascript:alert(1)", "https://a b"] {
            let err = super::handle("POST", "/api/open-url", Some(json!({ "url": url })))
                .await
                .unwrap_err();
            assert!(err.contains("only http(s)"), "{url}: {err}");
        }
    }

    /// Every button with hover help names its command (`data-cmd`, a key of
    /// `CLI_COMMANDS` in app.js, or "none"), and every name is defined.
    #[test]
    fn buttons_with_hover_help_name_their_commands() {
        let html = include_str!("../frontend/index.html");
        let js = include_str!("../frontend/app.js");
        let common = include_str!("../../ui-common/web/lexi-ui.js");
        let mut missing = Vec::new();
        let mut used = std::collections::BTreeSet::new();
        for src in [html, js, common] {
            let mut at = 0;
            while let Some(i) = src[at..].find("<button") {
                let start = at + i;
                let end = start + src[start..].find('>').expect("an unclosed <button");
                let tag = &src[start..end];
                if tag.contains("data-tip") && !tag.contains("data-cmd=") {
                    missing.push(tag.chars().take(120).collect::<String>());
                }
                at = end;
            }
            for part in src.split("data-cmd=\"").skip(1) {
                let name = &part[..part.find('"').unwrap()];
                if name != "none" && !name.starts_with("${") {
                    used.insert(name.to_string());
                }
            }
        }
        let undefined: Vec<&String> = used
            .iter()
            .filter(|n| !js.contains(&format!("\n  '{n}': ")))
            .collect();
        assert!(
            missing.is_empty(),
            "buttons with data-tip but no data-cmd:\n{}",
            missing.join("\n")
        );
        assert!(
            undefined.is_empty(),
            "data-cmd names missing from CLI_COMMANDS: {undefined:?}"
        );
        assert!(used.len() >= 6, "found only {} data-cmd names", used.len());
    }
}
