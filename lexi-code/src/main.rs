//! Lexi Code (`docs/coding-app-design.md`): a desktop app for coding
//! agents — a thin webview over `lexi_host::agents`, served in-process like
//! the Studio (`lexi-desktop`): no Node, no Python, no localhost server.

// Hide the extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod backend;
// The GUI themes, shared with the Studio.
#[path = "../../ui-common/themes.rs"]
mod themes;
// Opening web links in the browser, shared too.
#[path = "../../ui-common/links.rs"]
mod links;

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Mutex, OnceLock};

use futures_util::future::{abortable, AbortHandle};

/// Runs that can be stopped, by the id the webview gave them.
fn running() -> &'static Mutex<HashMap<String, AbortHandle>> {
    static RUNNING: OnceLock<Mutex<HashMap<String, AbortHandle>>> = OnceLock::new();
    RUNNING.get_or_init(Default::default)
}

/// Run `fut`; with a `request_id`, [`cancel_request`] can stop it — the
/// future is dropped, which ends the agent's process group (the turn isn't
/// saved).
async fn cancellable<T>(
    request_id: Option<String>,
    fut: impl Future<Output = Result<T, String>>,
) -> Result<T, String> {
    let Some(id) = request_id else {
        return fut.await;
    };
    let (fut, handle) = abortable(fut);
    let lock = || running().lock().unwrap_or_else(|p| p.into_inner());
    lock().insert(id.clone(), handle);
    let out = fut.await;
    lock().remove(&id);
    out.unwrap_or_else(|_| Err("stopped".into()))
}

/// Every plain call: `method` + `path` + an optional JSON body (see
/// [`backend::handle`]).
#[tauri::command]
async fn api(
    method: String,
    path: String,
    body: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    backend::handle(&method, &path, body).await
}

/// Start a task and run its first turn, streaming its events (JSON:
/// `{event: started|delta|step|tool|refused|plan, …}`) through `on_event`;
/// returns the task. Stop cancels it.
#[tauri::command]
async fn task_run(
    spec: serde_json::Value,
    on_event: tauri::ipc::Channel<String>,
    request_id: Option<String>,
) -> Result<serde_json::Value, String> {
    let emit = move |v: serde_json::Value| {
        let _ = on_event.send(v.to_string());
    };
    cancellable(request_id, backend::task_run(spec, emit)).await
}

/// Another turn of task `id`, streamed like [`task_run`]; returns the task.
#[tauri::command]
async fn task_continue(
    id: String,
    prompt: String,
    on_event: tauri::ipc::Channel<String>,
    request_id: Option<String>,
) -> Result<serde_json::Value, String> {
    let emit = move |v: serde_json::Value| {
        let _ = on_event.send(v.to_string());
    };
    cancellable(request_id, backend::task_continue(id, prompt, emit)).await
}

/// Run an effort's agents (`{repo, name, what: triage|implement|continue,
/// prompt?, agent?}`), streaming each event (with `who`) through
/// `on_event`; returns the effort. Stop cancels it.
#[tauri::command]
async fn effort_run(
    req: serde_json::Value,
    on_event: tauri::ipc::Channel<String>,
    request_id: Option<String>,
) -> Result<serde_json::Value, String> {
    let emit = move |v: serde_json::Value| {
        let _ = on_event.send(v.to_string());
    };
    cancellable(request_id, backend::effort_run(req, emit)).await
}

/// Stop a running task (the Stop button); whether it was still running.
#[tauri::command]
fn cancel_request(request_id: String) -> bool {
    let handle = running()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(&request_id);
    handle.map(|h| h.abort()).is_some()
}

fn main() {
    // Seed missing defaults on first launch (never overwrites existing files).
    if let Err(e) = lexi_host::ensure_home() {
        eprintln!("warning: could not prepare the Lexi home: {e}");
    }
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            api,
            task_run,
            task_continue,
            effort_run,
            cancel_request
        ])
        .run(tauri::generate_context!())
        .expect("error while running Lexi Code");
}

#[cfg(test)]
mod tests {
    use super::{cancel_request, cancellable};

    /// Both apps are released from one tag: Lexi Code's version (Cargo and
    /// tauri.conf.json) is the Studio's, and the CHANGELOG has a section for
    /// it (`## Unreleased` until the release).
    #[test]
    fn its_version_is_the_studios() {
        let version = |file: &str| -> String {
            let v: serde_json::Value = serde_json::from_str(file).unwrap();
            v["version"].as_str().unwrap().to_string()
        };
        let mine = version(include_str!("../tauri.conf.json"));
        assert_eq!(
            mine,
            env!("CARGO_PKG_VERSION"),
            "lexi-code: tauri.conf.json and Cargo.toml"
        );
        assert_eq!(
            mine,
            version(include_str!("../../lexi-desktop/tauri.conf.json")),
            "Lexi Code and the Studio have one version (bump both)"
        );
    }

    #[tokio::test]
    async fn stop_ends_a_run_that_never_finishes() {
        let id = "test-hung-run".to_string();
        let run = tokio::spawn(cancellable(Some(id.clone()), async {
            std::future::pending::<()>().await;
            Ok::<(), String>(())
        }));
        // Wait until it's registered, then stop it.
        while !super::running().lock().unwrap().contains_key(&id) {
            tokio::task::yield_now().await;
        }
        assert!(cancel_request(id.clone()));
        assert_eq!(run.await.unwrap(), Err("stopped".into()));
        assert!(!cancel_request(id));
    }
}
