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
//! Tasks run through [`task_run`] / [`task_continue`] (streamed).

use serde_json::{json, Value};

use lexi_host::agents;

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
        _ => Err(format!("no such call: {method} {path}")),
    }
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
