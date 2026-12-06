//! Python bindings for the `lexi-host` runtime: send prompts (buffered,
//! streaming, background), detached jobs, image generation and uploads.
//!
//! These are the private `lexi._lexi._*` functions; the public, documented
//! signatures are the Python wrappers in `python/lexi/`. Each call:
//! - seeds `~/.lexi-cli` (or `$LEXI_HOME`) with missing defaults, like the CLI;
//! - runs on one shared tokio runtime with the GIL released, checking for
//!   Ctrl-C while it waits;
//! - returns the CLI's `--json` shapes (`docs/spec/cli-machine-v1.md`), built by
//!   the same `lexi-host` code, and raises `lexi.LexiError` on failure.

use std::future::Future;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use lexi_host::{ChatMode, ChatRequest, HostError, PreparedChat, StreamEvent};
use pyo3::exceptions::{PyException, PyValueError};
use pyo3::prelude::*;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::{from_py, to_py};

pyo3::create_exception!(
    lexi,
    LexiError,
    PyException,
    "A Lexi operation failed (unknown provider, missing API key, provider error, …)."
);

fn lexi_err(e: impl std::fmt::Display) -> PyErr {
    LexiError::new_err(e.to_string())
}

fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("lexi-runtime")
            .build()
            .expect("failed to start the lexi runtime")
    })
}

/// How often a blocked call wakes to check for Ctrl-C.
const SIGNAL_CHECK: Duration = Duration::from_millis(100);

/// Run `fut` on the shared runtime and wait for it without holding the GIL.
/// A pending Python signal (Ctrl-C) cancels the task and is raised.
fn block_on<T, F>(py: Python<'_>, fut: F) -> PyResult<T>
where
    T: Send + 'static,
    F: Future<Output = Result<T, HostError>> + Send + 'static,
{
    let (tx, rx) = mpsc::channel();
    let task = runtime().spawn(async move {
        let _ = tx.send(fut.await);
    });
    let mut rx = rx;
    loop {
        // Receiver is Send but not Sync: move it through the GIL-free closure.
        let (got, back) = py.allow_threads(move || (rx.recv_timeout(SIGNAL_CHECK), rx));
        rx = back;
        match got {
            Ok(res) => return res.map_err(lexi_err),
            Err(RecvTimeoutError::Timeout) => {
                if let Err(e) = py.check_signals() {
                    task.abort();
                    return Err(e);
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(lexi_err("the lexi runtime task ended unexpectedly"))
            }
        }
    }
}

fn ensure_home() -> PyResult<()> {
    lexi_host::ensure_home().map_err(lexi_err)?;
    let notices = lexi_host::take_notices();
    if !notices.is_empty() {
        Python::with_gil(|py| -> PyResult<()> {
            let category = py.get_type_bound::<pyo3::exceptions::PyUserWarning>();
            for n in notices {
                PyErr::warn_bound(py, &category, &n, 1)?;
            }
            Ok(())
        })?;
    }
    Ok(())
}

// --- chat options -----------------------------------------------------------

/// The keyword options shared by `respond` / `stream` / `submit` / `prepare`
/// (the Python wrappers drop `None`s before passing them here).
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct ChatOpts {
    text: Option<String>,
    prompt: Option<String>,
    role: Option<String>,
    model: Option<String>,
    images: Vec<String>,
    params: Map<String, Value>,
    tools: Vec<String>,
    set: Value,
    unset: Vec<String>,
    validate: Option<bool>,
    cite: bool,
    raw: bool,
    output: Option<String>,
    out_dir: Option<String>,
    inputs: Vec<String>,
    /// This operation's time limit in seconds (0 = none).
    timeout: Option<u64>,
    /// One of the provider's keys by name (or write `provider#key`;
    /// `provider#` a key from before names).
    key: Option<String>,
    /// Common options (`{max_output_tokens: 500, reasoning: "high"}`).
    options: Map<String, Value>,
    /// A conversation: `[{role: user|assistant, content}…]` (the text, when
    /// given too, is its last user message).
    messages: Option<Vec<Value>>,
    /// The system prompt (of the conversation, or of the one prompt).
    system: Option<String>,
}

/// `provider#key` and `key=`: the provider and the key its requests use.
fn split_key(provider: &str, key: Option<&str>) -> PyResult<(String, Option<String>)> {
    lexi_host::config::split_key_arg(provider, key).map_err(lexi_err)
}

/// The argument the key admin functions take: `provider#key`, or the
/// provider alone when no key is named (`docs/key-storage-design.md` §12.5:
/// the functions that change a key refuse it, the ones that look cover
/// every key).
fn key_target(provider: &str, key: Option<&str>) -> PyResult<(String, String)> {
    let (p, k) = split_key(provider, key)?;
    let target = match k.as_deref() {
        Some(k) => format!("{p}#{k}"),
        None => p.clone(),
    };
    Ok((p, target))
}

/// Run `fut` with `timeout` as its time limit for provider requests, if given.
async fn timed<F: Future>(timeout: Option<u64>, fut: F) -> F::Output {
    match timeout {
        Some(secs) => lexi_host::with_request_timeout(secs, fut).await,
        None => fut.await,
    }
}

/// `set` as `{path: value}` or `[(path, value), …]`.
fn set_paths(v: &Value) -> PyResult<Vec<(String, Value)>> {
    match v {
        Value::Null => Ok(Vec::new()),
        Value::Object(m) => Ok(m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
        Value::Array(pairs) => pairs
            .iter()
            .map(|p| match p.as_array().map(Vec::as_slice) {
                Some([Value::String(k), v]) => Ok((k.clone(), v.clone())),
                _ => Err(PyValueError::new_err(
                    "set: expected a dict or (path, value) pairs",
                )),
            })
            .collect(),
        _ => Err(PyValueError::new_err(
            "set: expected a dict or (path, value) pairs",
        )),
    }
}

fn parse_opts(opts: &Bound<'_, PyAny>) -> PyResult<ChatOpts> {
    serde_json::from_value(from_py(opts)?).map_err(|e| PyValueError::new_err(e.to_string()))
}

/// Resolve the prompt and compose the chat (no network I/O), with the key
/// `provider#key` / `key=` names; also returns that key, for the requests
/// that follow.
fn prepare(
    provider: &str,
    opts: &ChatOpts,
    mode: ChatMode,
) -> PyResult<(PreparedChat, Option<String>)> {
    ensure_home()?;
    let (provider, key) = split_key(provider, opts.key.as_deref())?;
    let mut options = opts.options.clone();
    if let Some(sys) = &opts.system {
        options.insert("system".into(), Value::from(sys.as_str()));
    }
    let thread = match &opts.messages {
        None => None,
        Some(_) if opts.prompt.is_some() => {
            return Err(PyValueError::new_err(
                "pass messages or prompt (a saved prompt's name), not both",
            ))
        }
        Some(m) => {
            let mut m = m.clone();
            if let Some(t) = &opts.text {
                m.push(json!({ "role": "user", "content": t }));
            }
            Some(json!({ "messages": m }))
        }
    };
    let mut payload = match (&opts.text, &opts.prompt) {
        _ if thread.is_some() => json!({ "prompt": "" }),
        (Some(_), Some(_)) => {
            return Err(PyValueError::new_err(
                "pass either text or prompt (a saved prompt's name), not both",
            ))
        }
        (Some(t), None) => json!({ "prompt": t, "role": "user" }),
        (None, name) => lexi_host::config::resolve_prompt(name.as_deref()).map_err(lexi_err)?,
    };
    if let Some(role) = &opts.role {
        payload["role"] = Value::from(role.as_str());
    }
    let req = ChatRequest {
        prompt: payload,
        model: opts.model.clone(),
        images: lexi_host::resolve_images(&opts.images).map_err(lexi_err)?,
        overrides: opts.params.clone(),
        tool_presets: opts.tools.clone(),
        set_paths: set_paths(&opts.set)?,
        unset_paths: opts.unset.clone(),
        options,
        thread,
        skip_validation: !opts.validate.unwrap_or(true),
        output: opts.output.clone(),
    };
    let chat = lexi_host::config::with_key_sync(key.clone(), || {
        lexi_host::prepare_chat(&provider, &req, mode)
    })
    .map_err(lexi_err)?;
    Ok((chat, key))
}

fn mode_from(name: &str) -> PyResult<ChatMode> {
    match name {
        "buffered" => Ok(ChatMode::Buffered),
        "stream" => Ok(ChatMode::Stream),
        "background" => Ok(ChatMode::Background),
        other => Err(PyValueError::new_err(format!(
            "unknown chat mode {other:?}"
        ))),
    }
}

// --- chat -------------------------------------------------------------------

#[pyfunction]
fn _prepare<'py>(
    py: Python<'py>,
    provider: &str,
    opts: &Bound<'py, PyAny>,
    mode: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let (chat, _) = prepare(provider, &parse_opts(opts)?, mode_from(mode)?)?;
    to_py(
        py,
        &json!({ "provider": chat.provider, "model": chat.model, "body": chat.body }),
    )
}

#[pyfunction]
fn _respond<'py>(
    py: Python<'py>,
    provider: &str,
    opts: &Bound<'py, PyAny>,
    background: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let opts = parse_opts(opts)?;
    let mode = if background {
        ChatMode::Background
    } else {
        ChatMode::Buffered
    };
    let (chat, key) = prepare(provider, &opts, mode)?;
    let (cite, raw) = (opts.cite, opts.raw);
    let out_dir = PathBuf::from(opts.out_dir.as_deref().unwrap_or("."));
    let out = block_on(
        py,
        lexi_host::config::with_key(
            key,
            timed(opts.timeout, async move {
                let res = lexi_host::run_chat(&chat, |_| {}).await?;
                let saved = lexi_host::generate::save_artifacts(&chat, &res, &out_dir).await?;
                Ok(chat.result_value(&res, cite, raw, &saved))
            }),
        ),
    )?;
    to_py(py, &out)
}

/// The session `id` names, else the latest one.
fn session_id(a: &Args) -> PyResult<String> {
    match a.opt_str("id") {
        Some(id) => Ok(id.to_string()),
        None => lexi_host::sessions::latest_session_id()
            .map_err(lexi_err)?
            .ok_or_else(|| lexi_err("no sessions yet: start one with lexi.sessions.new()")),
    }
}

/// Send a turn to every participant of session `id` (else the latest) and
/// wait for every reply; returns the turn.
#[pyfunction]
#[pyo3(signature = (id, message))]
fn _session_send<'py>(
    py: Python<'py>,
    id: Option<String>,
    message: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    ensure_home()?;
    let id = match id {
        Some(id) => id,
        None => lexi_host::sessions::latest_session_id()
            .map_err(lexi_err)?
            .ok_or_else(|| lexi_err("no sessions yet: start one with lexi.sessions.new()"))?,
    };
    let message = from_py(message)?;
    let turn = block_on(py, async move {
        lexi_host::sessions::send_turn(&id, &message, |_| {}).await
    })?;
    to_py(py, &turn)
}

/// Judge (`kind="judge"`) or synthesize (`"synthesize"`) turn `turn` of
/// session `id` (default: the latest, its last turn); returns the judgement
/// or the synthesis.
#[pyfunction]
#[pyo3(signature = (id, kind, turn=None))]
fn _session_review<'py>(
    py: Python<'py>,
    id: Option<String>,
    kind: &str,
    turn: Option<usize>,
) -> PyResult<Bound<'py, PyAny>> {
    ensure_home()?;
    let id = match id {
        Some(id) => id,
        None => lexi_host::sessions::latest_session_id()
            .map_err(lexi_err)?
            .ok_or_else(|| lexi_err("no sessions yet: start one with lexi.sessions.new()"))?,
    };
    let synthesize = match kind {
        "judge" => false,
        "synthesize" => true,
        other => return Err(PyValueError::new_err(format!("unknown review {other:?}"))),
    };
    let out = block_on(py, async move {
        if synthesize {
            lexi_host::sessions::synthesize_turn(&id, turn, |_| {}).await
        } else {
            lexi_host::sessions::judge_turn(&id, turn, |_| {}).await
        }
    })?;
    to_py(py, &out)
}

/// Compress session `id` (`kind="compress"`: summarize its oldest `turns`
/// turns; returns the session) or start a new session from a summary of it
/// (`"new"`; returns the new session), the summary written by `with` (a
/// participant spec) or the session's synthesizer, judge or first participant.
#[pyfunction]
#[pyo3(signature = (id, kind, turns=None, with=None))]
fn _session_summarize<'py>(
    py: Python<'py>,
    id: Option<String>,
    kind: &str,
    turns: Option<usize>,
    with: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    ensure_home()?;
    let id = match id {
        Some(id) => id,
        None => lexi_host::sessions::latest_session_id()
            .map_err(lexi_err)?
            .ok_or_else(|| lexi_err("no sessions yet: start one with lexi.sessions.new()"))?,
    };
    let with = with.map(from_py).transpose()?.filter(|v| !v.is_null());
    let new = match kind {
        "compress" => false,
        "new" => true,
        other => return Err(PyValueError::new_err(format!("unknown summary {other:?}"))),
    };
    let out = block_on(py, async move {
        if new {
            lexi_host::sessions::new_session_from_summary(&id, with.as_ref(), |_| {}).await
        } else {
            lexi_host::sessions::compress_session(&id, turns, with.as_ref(), |_| {}).await
        }
    })?;
    to_py(py, &out)
}

#[pyfunction]
fn _submit<'py>(
    py: Python<'py>,
    provider: &str,
    opts: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let (chat, key) = prepare(provider, &parse_opts(opts)?, ChatMode::Background)?;
    // A job belongs to its key's account: its provider names the key.
    let label = match &key {
        Some(k) => format!("{}#{k}", chat.provider),
        None => chat.provider.clone(),
    };
    let out = block_on(
        py,
        lexi_host::config::with_key(key, async move {
            let st = lexi_host::submit_chat(&chat).await?;
            Ok(st.to_value(&label))
        }),
    )?;
    to_py(py, &out)
}

enum Event {
    Delta(String),
    Activity(String),
    Artifact(Value),
    Done(Value),
    Failed(String),
}

/// An iterator over a streamed response's events — `activity`, `delta`, then
/// `provider_done` (the NDJSON events of `lexi respond --stream --json`).
/// A failure raises `LexiError` instead of a `provider_done` with `error`.
#[pyclass(module = "lexi")]
struct ChatStream {
    provider: String,
    rx: Mutex<Option<Receiver<Event>>>,
    started: bool,
    task: tokio::task::AbortHandle,
}

impl Drop for ChatStream {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[pymethods]
impl ChatStream {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__<'py>(&mut self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
        if !self.started {
            self.started = true;
            return to_py(
                py,
                &json!({ "event": "provider_start", "provider": self.provider }),
            )
            .map(Some);
        }
        let mut guard = self.rx.lock().unwrap();
        let Some(mut rx) = guard.take() else {
            return Ok(None);
        };
        let event = loop {
            let (got, back) = py.allow_threads(move || (rx.recv_timeout(SIGNAL_CHECK), rx));
            rx = back;
            match got {
                Ok(ev) => break ev,
                Err(RecvTimeoutError::Timeout) => {
                    if let Err(e) = py.check_signals() {
                        self.task.abort();
                        return Err(e);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(lexi_err("the stream ended unexpectedly"));
                }
            }
        };
        let p = &self.provider;
        let value = match event {
            Event::Delta(text) => json!({ "event": "delta", "provider": p, "text": text }),
            Event::Activity(msg) => json!({ "event": "activity", "provider": p, "message": msg }),
            Event::Artifact(mut a) => {
                a["event"] = Value::from("artifact");
                a["provider"] = Value::from(p.as_str());
                a
            }
            Event::Done(mut done) => {
                done["event"] = Value::from("provider_done");
                done
            }
            Event::Failed(e) => return Err(lexi_err(e)),
        };
        if matches!(
            value["event"].as_str(),
            Some("delta" | "activity" | "artifact")
        ) {
            *guard = Some(rx); // more to come
        }
        to_py(py, &value).map(Some)
    }

    /// Stop the stream (also happens when the iterator is garbage-collected).
    fn close(&mut self) {
        self.task.abort();
        *self.rx.lock().unwrap() = None;
    }
}

#[pyfunction]
fn _stream(provider: &str, opts: &Bound<'_, PyAny>) -> PyResult<ChatStream> {
    let opts = parse_opts(opts)?;
    let (chat, key) = prepare(provider, &opts, ChatMode::Stream)?;
    let (cite, raw) = (opts.cite, opts.raw);
    let out_dir = PathBuf::from(opts.out_dir.as_deref().unwrap_or("."));
    let (tx, rx) = mpsc::channel();
    let timeout = opts.timeout;
    let task = runtime().spawn(lexi_host::config::with_key(
        key,
        timed(timeout, async move {
            let res = lexi_host::run_chat(&chat, |ev| {
                let _ = tx.send(match ev {
                    StreamEvent::Delta(t) => Event::Delta(t.to_string()),
                    StreamEvent::Activity("") => return,
                    StreamEvent::Activity(l) => Event::Activity(l.to_string()),
                });
            })
            .await;
            let res = match res {
                Ok(r) => r,
                Err(e) => {
                    let _ = tx.send(Event::Failed(e.to_string()));
                    return;
                }
            };
            match lexi_host::generate::save_artifacts(&chat, &res, &out_dir).await {
                Ok(saved) => {
                    for a in &saved {
                        let _ = tx.send(Event::Artifact(a.to_value()));
                    }
                    let _ = tx.send(Event::Done(chat.result_value(&res, cite, raw, &saved)));
                }
                Err(e) => {
                    let _ = tx.send(Event::Failed(e.to_string()));
                }
            }
        }),
    ));
    Ok(ChatStream {
        provider: provider.to_string(),
        rx: Mutex::new(Some(rx)),
        started: false,
        task: task.abort_handle(),
    })
}

// --- jobs -------------------------------------------------------------------

#[pyfunction]
#[pyo3(signature = (provider, id, key=None))]
fn _job_status<'py>(
    py: Python<'py>,
    provider: String,
    id: String,
    key: Option<String>,
) -> PyResult<Bound<'py, PyAny>> {
    ensure_home()?;
    let (name, key) = split_key(&provider, key.as_deref())?;
    let out = block_on(
        py,
        lexi_host::config::with_key(key, async move {
            let st = lexi_host::operation_status(&name, &id).await?;
            Ok(st.to_value(&provider))
        }),
    )?;
    to_py(py, &out)
}

#[pyfunction]
#[pyo3(signature = (provider, id, interval, timeout, key=None))]
fn _job_wait<'py>(
    py: Python<'py>,
    provider: String,
    id: String,
    interval: f64,
    timeout: f64,
    key: Option<String>,
) -> PyResult<Bound<'py, PyAny>> {
    ensure_home()?;
    let (name, key) = split_key(&provider, key.as_deref())?;
    if !interval.is_finite() || interval <= 0.0 || !timeout.is_finite() || timeout < 0.0 {
        return Err(PyValueError::new_err(
            "interval must be > 0 and timeout >= 0",
        ));
    }
    let polls = ((timeout / interval).ceil() as usize).max(1);
    let out = block_on(
        py,
        lexi_host::config::with_key(key, async move {
            let st =
                lexi_host::wait_operation(&name, &id, Duration::from_secs_f64(interval), polls)
                    .await?;
            Ok(st.to_value(&provider))
        }),
    )?;
    to_py(py, &out)
}

// --- media ------------------------------------------------------------------

#[pyfunction]
fn _embed<'py>(
    py: Python<'py>,
    provider: String,
    opts: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    ensure_home()?;
    let o = parse_opts(opts)?;
    let (provider, key) = split_key(&provider, o.key.as_deref())?;
    let req = lexi_host::EmbedRequest {
        inputs: o.inputs.clone(),
        model: o.model.clone(),
        overrides: o.params.clone(),
        set_paths: set_paths(&o.set)?,
        unset_paths: o.unset.clone(),
        skip_validation: !o.validate.unwrap_or(true),
    };
    let out = block_on(
        py,
        lexi_host::config::with_key(
            key,
            timed(
                o.timeout,
                async move { lexi_host::embed(&provider, &req).await },
            ),
        ),
    )?;
    to_py(py, &out)
}

#[pyfunction]
#[pyo3(signature = (provider, path, key=None))]
fn _upload<'py>(
    py: Python<'py>,
    provider: String,
    path: PathBuf,
    key: Option<String>,
) -> PyResult<Bound<'py, PyAny>> {
    ensure_home()?;
    let (name, key) = split_key(&provider, key.as_deref())?;
    let file_id = block_on(
        py,
        lexi_host::config::with_key(
            key,
            async move { lexi_host::upload_file(&name, &path).await },
        ),
    )?;
    to_py(py, &json!({ "provider": provider, "file_id": file_id }))
}

// --- admin --------------------------------------------------------------------

/// Typed access to an admin call's keyword arguments.
struct Args(Map<String, Value>);

impl Args {
    fn opt_str(&self, k: &str) -> Option<&str> {
        self.0.get(k).and_then(Value::as_str)
    }
    fn str(&self, k: &str) -> PyResult<&str> {
        self.opt_str(k)
            .ok_or_else(|| PyValueError::new_err(format!("{k} is required")))
    }
    fn string(&self, k: &str) -> PyResult<String> {
        self.str(k).map(str::to_string)
    }
    fn flag(&self, k: &str) -> bool {
        self.0.get(k).and_then(Value::as_bool).unwrap_or(false)
    }
    fn map(&self, k: &str) -> Map<String, Value> {
        self.0
            .get(k)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    }
}

fn require_provider(name: &str) -> Result<Value, HostError> {
    lexi_host::admin::provider_config(name)
}

/// The admin operations, by `group.verb` (the Python wrappers in
/// `python/lexi/{providers,models,prompts,config,apis}.py`). Results are the
/// CLI's `--json` shapes.
#[pyfunction]
fn _admin<'py>(py: Python<'py>, op: &str, args: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    use lexi_host::{admin, config as cfg};
    ensure_home()?;
    let a = match from_py(args)? {
        Value::Object(m) => Args(m),
        Value::Null => Args(Map::new()),
        _ => return Err(PyValueError::new_err("admin arguments must be a dict")),
    };
    let e = lexi_err;
    let out: Value = match op {
        // providers
        "providers.list" => json!(admin::provider_summaries().map_err(e)?),
        "providers.status" => {
            let name = a.string("name")?;
            let (provider, key) = split_key(&name, a.opt_str("key"))?;
            match key {
                // Named none: every key, and the variable (§12.5).
                None => block_on(py, async move {
                    lexi_host::check_provider_keys(&provider).await
                })?,
                Some(k) => {
                    let label = format!("{provider}{}", cfg::key_label(&k));
                    block_on(
                        py,
                        lexi_host::config::with_key(Some(k), async move {
                            let st = lexi_host::check_api_key(&provider).await?;
                            let mut v = st.to_value(&label);
                            v["provider"] = json!(provider);
                            Ok(v)
                        }),
                    )?
                }
            }
        }
        "providers.keys" => cfg::key_names(a.str("name")?).map_err(e)?,
        "providers.add_key" => {
            let (name, key) = (a.str("name")?, a.str("key")?);
            let added = cfg::add_named_key(name, key).map_err(e)?;
            json!({ "provider": name, "key_name": key, "added": added })
        }
        "providers.rename_key" => {
            let (name, old, new) = (a.str("name")?, a.str("old")?, a.str("new")?);
            cfg::rename_named_key(name, old, new).map_err(e)?;
            json!({ "provider": name, "renamed": old, "to": new })
        }
        "providers.delete_key" => {
            let (name, key) = (a.str("name")?, a.str("key")?);
            cfg::remove_named_key(name, key).map_err(e)?;
            json!({ "provider": name, "removed": key })
        }
        "providers.set_default_key" => {
            let (name, key) = (a.str("name")?, a.str("key")?);
            cfg::set_default_key(name, key).map_err(e)?;
            json!({ "provider": name, "default_key": key })
        }
        "providers.add" => {
            let name = a.str("name")?;
            admin::create_provider(
                name,
                a.str("url")?,
                a.str("default_model")?,
                match (a.opt_str("key_name"), a.opt_str("api_key")) {
                    (Some(n), Some(k)) => Some((n, k)),
                    (None, Some(_)) => {
                        return Err(lexi_err(lexi_host::HostError::Invalid(
                            "api_key needs key_name: the name of the key it saves".into(),
                        )))
                    }
                    _ => None,
                },
                a.opt_str("api").unwrap_or("chat-completions"),
                a.opt_str("hosted_models").unwrap_or("/models"),
            )
            .map_err(e)?;
            json!({ "added": name })
        }
        "providers.rename" => {
            let (old, new) = (a.str("old")?, a.str("new")?);
            cfg::rename_provider(old, new).map_err(e)?;
            json!({ "renamed": old, "to": new })
        }
        "providers.remove" => {
            let name = a.str("name")?;
            cfg::remove_provider(name).map_err(e)?;
            json!({ "removed": name })
        }
        "providers.set_key" => {
            let (name, target) = key_target(a.str("name")?, a.opt_str("key_name"))?;
            require_provider(&name).map_err(e)?;
            let mut saved = cfg::set_api_key(&target, a.str("key")?)
                .map_err(e)?
                .to_value();
            saved["provider"] = json!(name);
            saved["key_name"] = json!(target.split_once('#').map(|(_, k)| k));
            saved
        }
        "providers.show_key" => {
            let (_, target) = key_target(a.str("name")?, a.opt_str("key_name"))?;
            admin::api_key_info(&target, a.flag("reveal")).map_err(e)?
        }
        "providers.key_sources" => {
            let (_, target) = key_target(a.str("name")?, a.opt_str("key_name"))?;
            cfg::key_source_list(&target).map_err(e)?
        }
        "providers.add_key_source" => {
            let (_, target) = key_target(a.str("name")?, a.opt_str("key_name"))?;
            let source = a.0.get("source").cloned().unwrap_or(Value::Null);
            cfg::add_key_source(&target, &source, a.flag("first")).map_err(e)?
        }
        "providers.remove_key_source" => {
            let (name, target) = key_target(a.str("name")?, a.opt_str("key_name"))?;
            let source = a.0.get("source").cloned().unwrap_or(Value::Null);
            let removed = cfg::remove_key_source(&target, &source).map_err(e)?;
            json!({ "provider": name, "removed": removed })
        }
        "providers.upgrade" => {
            cfg::upgrade_provider(a.str("name")?, a.opt_str("template"), a.flag("apply"))
                .map_err(e)?
        }
        "providers.apis" => json!(cfg::provider_apis(a.str("name")?).map_err(e)?),
        "providers.add_api" => {
            let name = a.str("name")?;
            let mut b = Map::new();
            b.insert("api".into(), Value::from(a.str("api")?));
            for (k, key) in [
                ("for", "for"),
                ("default_model", "default_model"),
                ("url", "url"),
            ] {
                if let Some(v) = a.0.get(k).filter(|v| !v.is_null()) {
                    b.insert(key.into(), v.clone());
                }
            }
            let existed = cfg::add_provider_api(name, &b).map_err(e)?;
            json!({ "provider": name, "api": b["api"], "existed": existed })
        }
        "providers.remove_api" => {
            let (name, api) = (a.str("name")?, a.str("api")?);
            cfg::remove_provider_api(name, api).map_err(e)?;
            json!({ "provider": name, "removed": api })
        }
        "providers.remove_key" => {
            let (name, target) = key_target(a.str("name")?, a.opt_str("key_name"))?;
            require_provider(&name).map_err(e)?;
            json!({ "removed": cfg::remove_api_key(&target).map_err(e)? })
        }

        // models
        "models.list" => {
            let p = a.str("provider")?;
            require_provider(p).map_err(e)?;
            json!(lexi_host::models::model_summaries(p).map_err(e)?)
        }
        "models.tag" => {
            let (p, m) = (a.str("provider")?, a.str("model")?);
            if a.flag("clear") {
                let had = lexi_host::models::clear_model_tags(p, m).map_err(e)?;
                json!({ "provider": p, "model": m, "cleared": had })
            } else {
                let ops: Vec<String> =
                    a.0.get("ops")
                        .and_then(Value::as_array)
                        .map(|v| {
                            v.iter()
                                .filter_map(Value::as_str)
                                .map(String::from)
                                .collect()
                        })
                        .unwrap_or_default();
                let now = lexi_host::models::tag_model(p, m, &ops).map_err(e)?;
                json!({ "provider": p, "model": m, "tags": now })
            }
        }
        "models.tags" => {
            lexi_host::models::classify(a.str("provider")?, a.str("model")?).map_err(e)?
        }
        "models.resolve" => {
            let r = lexi_host::models::resolve_model(
                a.str("provider")?,
                a.opt_str("model"),
                a.opt_str("output"),
            )
            .map_err(e)?;
            json!({ "provider": r.provider, "model": r.model, "api": r.api, "kind": r.kind, "tags": r.tags })
        }
        "tags.vocabulary" => lexi_host::models::tag_vocabulary(),
        "models.hosted_schema" => {
            lexi_host::hosted::hosted_schema(a.str("provider")?).map_err(e)?
        }
        "models.hosted" => {
            let p = a.string("provider")?;
            let cached = a.flag("cached");
            let tags: Vec<String> =
                a.0.get("tags")
                    .and_then(Value::as_array)
                    .map(|v| {
                        v.iter()
                            .filter_map(Value::as_str)
                            .map(String::from)
                            .collect()
                    })
                    .unwrap_or_default();
            let (p, key) = split_key(&p, a.opt_str("key"))?;
            Value::Array(block_on(
                py,
                lexi_host::config::with_key(key, async move {
                    lexi_host::models::hosted_summaries(&p, cached, &tags).await
                }),
            )?)
        }
        "models.default" => {
            lexi_host::models::defaults(a.str("provider")?, a.opt_str("kind")).map_err(e)?
        }
        "models.set_default" => {
            let (p, kind) = (a.str("provider")?, a.opt_str("kind"));
            match a.opt_str("model") {
                Some(m) => lexi_host::models::set_default(p, m, kind).map_err(e)?,
                None => lexi_host::models::clear_default(p, kind.unwrap_or("chat")).map_err(e)?,
            }
        }
        "models.clear_default" => {
            lexi_host::models::clear_default(a.str("provider")?, a.str("kind")?).map_err(e)?
        }
        "models.add" => {
            let (p, m) = (a.str("provider")?, a.str("model")?);
            require_provider(p).map_err(e)?;
            let existed =
                cfg::upsert_model(p, m, &a.map("fields"), a.flag("default")).map_err(e)?;
            json!({ "provider": p, "model": m, "existed": existed })
        }
        "models.remove" => {
            let (p, m) = (a.str("provider")?, a.str("model")?);
            require_provider(p).map_err(e)?;
            cfg::delete_model(p, m).map_err(e)?;
            json!({ "provider": p, "removed": m })
        }
        "models.aliases" => {
            let p = a.str("provider")?;
            require_provider(p).map_err(e)?;
            let mut aliases: Vec<_> = cfg::model_aliases(p).map_err(e)?.into_iter().collect();
            aliases.sort_by(|x, y| x.0.cmp(&y.0));
            Value::Array(
                aliases
                    .into_iter()
                    .map(|(alias, model)| json!({ "alias": alias, "model": model }))
                    .collect(),
            )
        }
        "models.set_alias" => {
            let (p, al, m) = (a.str("provider")?, a.str("alias")?, a.str("model")?);
            require_provider(p).map_err(e)?;
            cfg::set_model_alias(p, al, m).map_err(e)?;
            json!({ "provider": p, "alias": al, "model": m })
        }
        "models.remove_alias" => {
            let (p, al) = (a.str("provider")?, a.str("alias")?);
            require_provider(p).map_err(e)?;
            cfg::delete_model_alias(p, al).map_err(e)?;
            json!({ "provider": p, "removed": al })
        }

        // options
        // sessions
        "sessions.new" => {
            lexi_host::sessions::new_session(&Value::Object(a.map("spec"))).map_err(e)?
        }
        "sessions.list" => json!(lexi_host::sessions::list_sessions().map_err(e)?),
        "sessions.limits" => {
            lexi_host::sessions::set_session_limits(&Value::Object(a.map("limits"))).map_err(e)?
        }
        "sessions.get" => lexi_host::sessions::get_session(&session_id(&a)?).map_err(e)?,
        "sessions.update" => {
            lexi_host::sessions::update_session(&session_id(&a)?, &Value::Object(a.map("patch")))
                .map_err(e)?
        }
        "sessions.remove" => {
            let ids: Vec<String> =
                a.0.get("ids")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect();
            let dry_run = a.0.get("dry_run").and_then(Value::as_bool).unwrap_or(false);
            lexi_host::sessions::remove_sessions(&ids, a.opt_str("older_than"), dry_run)
                .map_err(e)?
        }
        "sessions.carry" => {
            let turn = a.0.get("turn").and_then(Value::as_u64).unwrap_or(0) as usize;
            lexi_host::sessions::choose_reply(&session_id(&a)?, turn, a.opt_str("participant"))
                .map_err(e)?
        }
        "sessions.usage" => {
            lexi_host::sessions::session_usage(&session_id(&a)?, a.opt_str("message")).map_err(e)?
        }
        "agents.list" => json!(block_on(py, async move {
            lexi_host::agents::list_agents().await
        })?),
        "agents.show" => {
            let name = a.string("name")?;
            block_on(
                py,
                async move { lexi_host::agents::show_agent(&name).await },
            )?
        }
        "agents.drivers" => json!(lexi_host::agents::list_drivers().map_err(e)?),
        "agents.set" => {
            lexi_host::agents::set_agent(a.str("name")?, &Value::Object(a.map("patch")))
                .map_err(e)?
        }
        "agents.add" => lexi_host::agents::add_agent(
            a.str("name")?,
            a.str("driver")?,
            &Value::Object(a.map("patch")),
        )
        .map_err(e)?,
        "agents.remove" => lexi_host::agents::remove_agent(a.str("name")?).map_err(e)?,
        "agents.run" => {
            let spec = Value::Object(a.map("spec"));
            let timeout = a.0.get("timeout").and_then(Value::as_u64);
            block_on(py, async move {
                timed(timeout, lexi_host::agents::run_task(&spec, |_| {})).await
            })?
        }
        "agents.tasks.continue" => {
            let id = a.opt_str("id").map(String::from);
            let prompt = a.string("prompt")?;
            let timeout = a.0.get("timeout").and_then(Value::as_u64);
            block_on(py, async move {
                timed(
                    timeout,
                    lexi_host::agents::continue_task(id.as_deref(), &prompt, |_| {}),
                )
                .await
            })?
        }
        "agents.tasks.list" => json!(lexi_host::agents::list_tasks().map_err(e)?),
        "agents.tasks.diff" => lexi_host::agents::task_diff(
            a.opt_str("id"),
            a.0.get("turn").and_then(Value::as_u64).map(|n| n as usize),
        )
        .map_err(e)?,
        "agents.tasks.apply" => lexi_host::agents::apply_task(
            a.opt_str("id"),
            a.0.get("turn").and_then(Value::as_u64).map(|n| n as usize),
            a.flag("dry_run"),
        )
        .map_err(e)?,
        "agents.compare" => {
            let spec = Value::Object(a.map("spec"));
            let timeout = a.0.get("timeout").and_then(Value::as_u64);
            block_on(py, async move {
                timed(timeout, lexi_host::agents::compare_agents(&spec, |_, _| {})).await
            })?
        }
        "agents.judge" => {
            let id = a.opt_str("id").map(String::from);
            let judge = a.opt_str("judge").map(String::from);
            block_on(py, async move {
                lexi_host::agents::judge_comparison(id.as_deref(), judge.as_deref()).await
            })?
        }
        "agents.comparisons.list" => json!(lexi_host::agents::list_comparisons().map_err(e)?),
        "agents.comparisons.get" => {
            let id = match a.opt_str("id") {
                Some(i) => i.to_string(),
                None => lexi_host::agents::latest_comparison_id()
                    .map_err(e)?
                    .ok_or_else(|| lexi_err("there's no comparison yet"))?,
            };
            lexi_host::agents::get_comparison(&id).map_err(e)?
        }
        "agents.comparisons.remove" => {
            let ids: Vec<String> =
                a.0.get("ids")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default();
            lexi_host::agents::remove_comparisons(&ids).map_err(e)?
        }
        "agents.trusted" => json!(lexi_host::agents::trusted_folders().map_err(e)?),
        "agents.trust" => json!(lexi_host::agents::trust_folder(a.str("path")?).map_err(e)?),
        "agents.untrust" => json!(lexi_host::agents::untrust_folder(a.str("path")?).map_err(e)?),
        "agents.is_trusted" => json!(lexi_host::agents::is_trusted(a.str("path")?).map_err(e)?),
        "agents.tasks.get" => {
            let id = match a.opt_str("id") {
                Some(i) => i.to_string(),
                None => lexi_host::agents::latest_task_id()
                    .map_err(e)?
                    .ok_or_else(|| lexi_err("there's no task yet"))?,
            };
            lexi_host::agents::get_task(&id).map_err(e)?
        }
        "agents.tasks.remove" => {
            let ids: Vec<String> =
                a.0.get("ids")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default();
            lexi_host::agents::remove_tasks(&ids, a.opt_str("older_than"), a.flag("dry_run"))
                .map_err(e)?
        }
        "efforts.start" => {
            let spec = Value::Object(a.map("spec"));
            let run = a.0.get("run").and_then(Value::as_bool).unwrap_or(true);
            let timeout = a.0.get("timeout").and_then(Value::as_u64);
            let started = lexi_host::efforts::start_effort(&spec).map_err(e)?;
            if run {
                let repo = spec["repo"].as_str().unwrap_or(".").to_string();
                let name = started["name"].as_str().unwrap_or_default().to_string();
                block_on(py, async move {
                    timed(
                        timeout,
                        lexi_host::efforts::implement(&repo, Some(&name), |_, _| {}),
                    )
                    .await
                })?
            } else {
                started
            }
        }
        "efforts.implement" => {
            let repo = a.opt_str("repo").unwrap_or(".").to_string();
            let name = a.opt_str("name").map(String::from);
            let timeout = a.0.get("timeout").and_then(Value::as_u64);
            block_on(py, async move {
                timed(
                    timeout,
                    lexi_host::efforts::implement(&repo, name.as_deref(), |_, _| {}),
                )
                .await
            })?
        }
        "efforts.continue" => {
            let repo = a.opt_str("repo").unwrap_or(".").to_string();
            let name = a.opt_str("name").map(String::from);
            let agent = a.opt_str("agent").map(String::from);
            let prompt = a.string("prompt")?;
            let timeout = a.0.get("timeout").and_then(Value::as_u64);
            block_on(py, async move {
                timed(
                    timeout,
                    lexi_host::efforts::continue_attempt(
                        &repo,
                        name.as_deref(),
                        agent.as_deref(),
                        &prompt,
                        |_, _| {},
                    ),
                )
                .await
            })?
        }
        "efforts.check" => {
            let repo = a.opt_str("repo").unwrap_or(".").to_string();
            let name = a.opt_str("name").map(String::from);
            let spec = Value::Object(a.map("spec"));
            block_on(py, async move {
                lexi_host::efforts::check_attempts(&repo, name.as_deref(), &spec).await
            })?
        }
        "efforts.judge" => {
            let repo = a.opt_str("repo").unwrap_or(".").to_string();
            let name = a.opt_str("name").map(String::from);
            let judge = a.opt_str("judge").map(String::from);
            block_on(py, async move {
                lexi_host::efforts::judge_effort(&repo, name.as_deref(), judge.as_deref()).await
            })?
        }
        "efforts.diff" => lexi_host::efforts::effort_diff(
            a.opt_str("repo").unwrap_or("."),
            a.opt_str("name"),
            a.opt_str("attempt"),
            a.opt_str("against"),
        )
        .map_err(e)?,
        "efforts.pick" => lexi_host::efforts::pick(
            a.opt_str("repo").unwrap_or("."),
            a.opt_str("name"),
            a.str("agent")?,
        )
        .map_err(e)?,
        "efforts.round" => {
            let repo = a.opt_str("repo").unwrap_or(".").to_string();
            let name = a.opt_str("name").map(String::from);
            let spec = Value::Object(a.map("spec"));
            let timeout = a.0.get("timeout").and_then(Value::as_u64);
            block_on(py, async move {
                timed(
                    timeout,
                    lexi_host::efforts::next_round(&repo, name.as_deref(), &spec, |_, _| {}),
                )
                .await
            })?
        }
        "efforts.review" => {
            let repo = a.opt_str("repo").unwrap_or(".").to_string();
            let name = a.opt_str("name").map(String::from);
            let spec = Value::Object(a.map("spec"));
            let timeout = a.0.get("timeout").and_then(Value::as_u64);
            block_on(py, async move {
                timed(
                    timeout,
                    lexi_host::efforts::cross_review(&repo, name.as_deref(), &spec, |_, _| {}),
                )
                .await
            })?
        }
        "efforts.synthesize" => {
            let repo = a.opt_str("repo").unwrap_or(".").to_string();
            let name = a.opt_str("name").map(String::from);
            let spec = Value::Object(a.map("spec"));
            let timeout = a.0.get("timeout").and_then(Value::as_u64);
            block_on(py, async move {
                timed(
                    timeout,
                    lexi_host::efforts::synthesize(&repo, name.as_deref(), &spec, |_, _| {}),
                )
                .await
            })?
        }
        "efforts.use_branch" => lexi_host::efforts::use_branch(
            a.opt_str("repo").unwrap_or("."),
            a.opt_str("name"),
            a.str("branch")?,
        )
        .map_err(e)?,
        "efforts.triage" => {
            let repo = a.opt_str("repo").unwrap_or(".").to_string();
            let name = a.opt_str("name").map(String::from);
            let spec = Value::Object(a.map("spec"));
            let timeout = a.0.get("timeout").and_then(Value::as_u64);
            block_on(py, async move {
                timed(
                    timeout,
                    lexi_host::efforts::triage(&repo, name.as_deref(), &spec, |_, _| {}),
                )
                .await
            })?
        }
        "efforts.shape" => lexi_host::efforts::choose_shape(
            a.opt_str("repo").unwrap_or("."),
            a.opt_str("name"),
            &Value::Object(a.map("spec")),
        )
        .map_err(e)?,
        "efforts.budget" => lexi_host::efforts::set_budget(
            a.opt_str("repo").unwrap_or("."),
            a.opt_str("name"),
            a.0.get("usd").and_then(Value::as_f64),
        )
        .map_err(e)?,
        "efforts.design" => {
            let repo = a.opt_str("repo").unwrap_or(".").to_string();
            let name = a.opt_str("name").map(String::from);
            let spec = Value::Object(a.map("spec"));
            let timeout = a.0.get("timeout").and_then(Value::as_u64);
            block_on(py, async move {
                timed(
                    timeout,
                    lexi_host::efforts::design_turn(&repo, name.as_deref(), &spec, |_, _| {}),
                )
                .await
            })?
        }
        "efforts.approve_design" => {
            lexi_host::efforts::approve_design(a.opt_str("repo").unwrap_or("."), a.opt_str("name"))
                .map_err(e)?
        }
        "efforts.list" => {
            json!(lexi_host::efforts::list_efforts(a.opt_str("repo").unwrap_or(".")).map_err(e)?)
        }
        "efforts.get" => {
            lexi_host::efforts::get_effort(a.opt_str("repo").unwrap_or("."), a.opt_str("name"))
                .map_err(e)?
        }
        "efforts.ship" => lexi_host::efforts::ship(
            a.opt_str("repo").unwrap_or("."),
            a.opt_str("name"),
            &Value::Object(a.map("spec")),
        )
        .map_err(e)?,
        "efforts.close" => {
            let keep: Vec<String> =
                a.0.get("keep")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default();
            lexi_host::efforts::close_effort(
                a.opt_str("repo").unwrap_or("."),
                a.opt_str("name"),
                &keep,
            )
            .map_err(e)?
        }
        "efforts.remove" => {
            let names: Vec<String> =
                a.0.get("names")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default();
            lexi_host::efforts::remove_efforts(a.opt_str("repo").unwrap_or("."), &names)
                .map_err(e)?
        }
        "sessions.prune" => {
            let turns = a.0.get("turns").and_then(Value::as_u64).unwrap_or(0) as usize;
            lexi_host::sessions::prune_session(&session_id(&a)?, turns).map_err(e)?
        }
        "sessions.participant" => {
            lexi_host::sessions::parse_participant(a.str("spec")?).map_err(e)?
        }

        "options.list" => lexi_host::options::list_options(a.opt_str("api")).map_err(e)?,
        "options.show_api" => lexi_host::options::options_for_api(a.str("api")?).map_err(e)?,
        "options.show" => lexi_host::options::options_for(
            &lexi_host::config::split_key_arg(a.str("provider")?, None)
                .map_err(e)?
                .0,
            a.opt_str("model"),
            a.opt_str("output"),
        )
        .map_err(e)?,

        // prompts
        "prompts.list" => json!(admin::prompt_summaries().map_err(e)?),
        "prompts.get" => {
            let name = a.str("name")?;
            admin::prompt_summaries()
                .map_err(e)?
                .into_iter()
                .find(|p| p["name"] == name)
                .ok_or_else(|| lexi_err(format!("prompt {name:?} not found")))?
        }
        "prompts.save" => admin::update_prompt(a.str("name")?, &a.map("fields")).map_err(e)?,
        "prompts.remove" => {
            let name = a.str("name")?;
            cfg::delete_prompt(name).map_err(e)?;
            json!({ "removed": name })
        }
        "prompts.activate" => {
            let name = a.str("name")?;
            cfg::set_active_prompt(name).map_err(e)?;
            json!({ "active": name })
        }

        // config (app settings)
        "config.list" => Value::Object(admin::settings().map_err(e)?),
        "config.get" => {
            let key = a.str("key")?;
            let v = admin::settings()
                .map_err(e)?
                .get(key)
                .cloned()
                .ok_or_else(|| lexi_err(format!("config key {key:?} not found")))?;
            json!({ "key": key, "value": v })
        }
        "config.set" => {
            let key = a.str("key")?;
            let value = a.0.get("value").cloned().unwrap_or(Value::Null);
            let mut update = Map::new();
            update.insert(key.to_string(), value.clone());
            cfg::set_config(&update).map_err(e)?;
            json!({ "key": key, "value": value })
        }
        "config.remove" => {
            let key = a.str("key")?;
            if !cfg::delete_config(key).map_err(e)? {
                return Err(lexi_err(format!("config key {key:?} not found")));
            }
            json!({ "removed": key })
        }

        // API definitions
        "apis.list" => json!(admin::api_summaries().map_err(e)?),
        "apis.show" => cfg::load_api_def(a.str("name")?).map_err(e)?,
        "apis.validate" => {
            let name = a.str("name")?;
            let (valid, errors) = cfg::validate_api_def(name).map_err(e)?;
            json!({ "name": name, "valid": valid, "errors": errors })
        }
        "apis.preview" => cfg::preview_api_def(
            a.opt_str("name"),
            a.opt_str("yaml"),
            a.opt_str("prompt").unwrap_or("Sample prompt"),
            a.opt_str("model").unwrap_or("sample-model"),
            a.opt_str("role").unwrap_or("user"),
        )
        .map_err(e)?,
        "apis.create" => {
            let name = a.str("name")?;
            if cfg::load_api_def(name).is_ok() {
                return Err(lexi_err(format!(
                    "API definition {name:?} already exists; use apis.edit to modify it"
                )));
            }
            cfg::create_api_def(
                name,
                a.opt_str("template"),
                a.opt_str("path"),
                a.opt_str("text_path"),
            )
            .map_err(e)?;
            json!({ "created": name })
        }
        "apis.edit" => {
            let name = a.str("name")?;
            let meta: Vec<(String, String)> = a
                .map("metadata")
                .into_iter()
                .map(|(k, v)| {
                    (
                        k,
                        v.as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| v.to_string()),
                    )
                })
                .collect();
            cfg::edit_api_def(name, a.opt_str("path"), a.opt_str("text_path"), &meta).map_err(e)?;
            json!({ "updated": name })
        }
        "apis.save" => {
            let name = a.str("name")?;
            if cfg::embedded_api_names().contains(&name) {
                return Err(lexi_err(format!(
                    "{name:?} is a shipped definition and can't be replaced; save under another name"
                )));
            }
            let errors = cfg::save_api_raw(name, a.str("yaml")?).map_err(e)?;
            json!({ "saved": name, "valid": errors.is_empty(), "errors": errors })
        }
        "apis.remove" => {
            let name = a.str("name")?;
            cfg::delete_api_def(name).map_err(e)?;
            json!({ "removed": name })
        }
        other => {
            return Err(PyValueError::new_err(format!(
                "unknown admin operation {other:?}"
            )))
        }
    };
    to_py(py, &out)
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("LexiError", m.py().get_type_bound::<LexiError>())?;
    m.add_class::<ChatStream>()?;
    m.add_function(wrap_pyfunction!(_prepare, m)?)?;
    m.add_function(wrap_pyfunction!(_respond, m)?)?;
    m.add_function(wrap_pyfunction!(_session_send, m)?)?;
    m.add_function(wrap_pyfunction!(_session_review, m)?)?;
    m.add_function(wrap_pyfunction!(_session_summarize, m)?)?;
    m.add_function(wrap_pyfunction!(_submit, m)?)?;
    m.add_function(wrap_pyfunction!(_stream, m)?)?;
    m.add_function(wrap_pyfunction!(_job_status, m)?)?;
    m.add_function(wrap_pyfunction!(_job_wait, m)?)?;
    m.add_function(wrap_pyfunction!(_upload, m)?)?;
    m.add_function(wrap_pyfunction!(_embed, m)?)?;
    m.add_function(wrap_pyfunction!(_admin, m)?)?;
    Ok(())
}
