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

/// Run an effort's agents, each event sent as JSON (with `who`: the
/// attempt or role, e.g. `codex`, `claude-code triaging`) through `emit`:
/// `req` is `{repo, name, what: triage | implement | continue, prompt?
/// (continue), agent? (continue: one attempt; triage: who sizes it)}`.
/// Returns the effort.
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
        other => return Err(format!("no such step: {other:?}")),
    };
    r.map_err(|e| e.to_string())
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
                "agents:\n  claude-code:\n    command: ['{py}', '{}']\n  claude-code-acp:\n    command: ['{py}', '{}']\n",
                fixture("fake_claude.py"),
                fixture("fake_acp.py")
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

    /// Every button with hover help names its command (`data-cmd`, a key of
    /// `CLI_COMMANDS` in app.js, or "none"), and every name is defined.
    #[test]
    fn buttons_with_hover_help_name_their_commands() {
        let html = include_str!("../frontend/index.html");
        let js = include_str!("../frontend/app.js");
        let mut missing = Vec::new();
        let mut used = std::collections::BTreeSet::new();
        for src in [html, js] {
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
