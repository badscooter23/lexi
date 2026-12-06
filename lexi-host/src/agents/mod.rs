//! Coding agents, a layer of their own beside providers
//! (`docs/agent-abstraction.md`): **drivers** say how Lexi talks to one kind
//! of agent CLI (shipped in `lexi-core/agents/`, or yours in
//! `agents/drivers/`); **agents** are configured in `agents/agents.yaml`
//! (which driver, command, model, settings, and how a run is billed); a
//! **task** gives an agent a prompt and a folder, and runs a turn of it
//! ([`run_task`], [`continue_task`]).
//!
//! Every shipped driver is also an agent of the same name, with the
//! driver's defaults, unless `agents.yaml` changes it; `agents.yaml` can
//! add agents of its own (`claude-opus: {driver: claude-code, model:
//! opus}`). Nothing is seeded: a new shipped driver shows up by itself.

mod acp;
mod compare;
mod run;
mod tasks;

use std::path::PathBuf;

use serde_json::{json, Map, Value};

use crate::{config, HostError};

pub use compare::{
    compare_agents, get_comparison, judge_comparison, latest_comparison_id, list_comparisons,
    remove_comparisons, DEFAULT_AGENT_DIFF_CHARS,
};
pub use run::AgentEvent;
pub use tasks::{
    apply_task, continue_task, get_task, latest_task_id, list_tasks, remove_tasks, run_task,
    task_diff, DEFAULT_AGENT_TASKS_KEEP,
};
pub(crate) use tasks::{
    expand_home, forget_task, real_path, retarget_task, set_task_round, start_task, tag_task,
    EffortCopy,
};

/// The shipped drivers (always win over a driver file of the same name).
const SHIPPED: &[(&str, &str)] = &[
    (
        "claude-code",
        include_str!("../../../lexi-core/agents/claude-code.yaml"),
    ),
    (
        "codex",
        include_str!("../../../lexi-core/agents/codex.yaml"),
    ),
    (
        "claude-code-acp",
        include_str!("../../../lexi-core/agents/claude-code-acp.yaml"),
    ),
    (
        "codex-acp",
        include_str!("../../../lexi-core/agents/codex-acp.yaml"),
    ),
    (
        "gemini",
        include_str!("../../../lexi-core/agents/gemini.yaml"),
    ),
    ("agy", include_str!("../../../lexi-core/agents/agy.yaml")),
];

fn agents_dir() -> PathBuf {
    config::lexi_home().join("agents")
}

fn agents_file() -> PathBuf {
    agents_dir().join("agents.yaml")
}

/// A name for an agent or a driver: letters, digits, `-` and `_`.
fn check_name(what: &str, name: &str) -> Result<(), HostError> {
    let ok = !name.is_empty()
        && name.len() <= 48
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err(HostError::Invalid(format!(
            "{what} names are letters, digits, - and _ (at most 48), not {name:?}"
        )))
    }
}

/// A driver by name: a shipped one, else `agents/drivers/<name>.yaml`.
pub(crate) fn driver(name: &str) -> Result<Value, HostError> {
    if let Some((_, text)) = SHIPPED.iter().find(|(n, _)| *n == name) {
        return Ok(serde_yaml::from_str(text)?);
    }
    check_name("driver", name)?;
    let path = agents_dir().join("drivers").join(format!("{name}.yaml"));
    let text = std::fs::read_to_string(&path).map_err(|_| {
        HostError::Invalid(format!(
            "no agent driver {name:?} (shipped: {}; yours go in {})",
            SHIPPED
                .iter()
                .map(|(n, _)| *n)
                .collect::<Vec<_>>()
                .join(", "),
            path.parent().unwrap_or(&path).display()
        ))
    })?;
    let def: Value = serde_yaml::from_str(&text)?;
    let errors = lexi_core::validate_driver(&def);
    if !errors.is_empty() {
        return Err(HostError::Config(format!(
            "{}: {}",
            path.display(),
            errors.join(" ")
        )));
    }
    Ok(def)
}

/// The drivers: the shipped ones, then yours. `[{name, title, kind,
/// description, shipped, models, settings, keys, setup}]`.
pub fn list_drivers() -> Result<Vec<Value>, HostError> {
    let mut names: Vec<String> = SHIPPED.iter().map(|(n, _)| n.to_string()).collect();
    if let Ok(rd) = std::fs::read_dir(agents_dir().join("drivers")) {
        let mut mine: Vec<String> = rd
            .flatten()
            .filter_map(|e| {
                e.file_name()
                    .to_string_lossy()
                    .strip_suffix(".yaml")
                    .map(String::from)
            })
            .filter(|n| !names.contains(n))
            .collect();
        mine.sort();
        names.extend(mine);
    }
    names
        .iter()
        .map(|n| {
            let d = driver(n)?;
            Ok(json!({
                "name": n,
                "title": d.get("title").cloned().unwrap_or(Value::from(n.as_str())),
                "kind": d["kind"],
                "description": d["description"],
                "shipped": SHIPPED.iter().any(|(s, _)| s == n),
                "models": d.get("models").cloned().unwrap_or_else(|| json!([])),
                "settings": d.get("settings").cloned().unwrap_or_else(|| json!({})),
                "keys": d.get("keys").cloned().unwrap_or_else(|| json!({})),
                "setup": d["setup"],
            }))
        })
        .collect()
}

/// `agents.yaml` as written (`{agents: {name: entry}}`); empty when there's
/// none.
fn read_agents_doc() -> Result<Map<String, Value>, HostError> {
    let path = agents_file();
    let mut doc = match std::fs::read_to_string(&path) {
        Ok(t) if !t.trim().is_empty() => match serde_yaml::from_str::<Value>(&t)? {
            Value::Object(m) => m,
            _ => {
                return Err(HostError::Config(format!(
                    "{} isn't a mapping (agents: {{NAME: …}})",
                    path.display()
                )))
            }
        },
        _ => Map::new(),
    };
    if !doc.get("agents").is_some_and(Value::is_object) {
        doc.insert("agents".into(), json!({}));
    }
    Ok(doc)
}

fn write_agents_doc(doc: Map<String, Value>) -> Result<(), HostError> {
    config::write_yaml(&agents_file(), &Value::Object(doc))
}

/// An agent's entry with its defaults filled in: `{driver, command?,
/// model?, billing, settings}` (`billing`: `"signin"` or `{key:
/// "anthropic#work"}`).
fn complete(name: &str, entry: Option<&Value>) -> Value {
    let mut e = entry.cloned().unwrap_or_else(|| json!({}));
    if !e.is_object() {
        e = json!({});
    }
    if e.get("driver").and_then(Value::as_str).is_none() {
        e["driver"] = Value::from(name);
    }
    if e.get("billing").is_none_or(Value::is_null) {
        e["billing"] = Value::from("signin");
    }
    if !e.get("settings").is_some_and(Value::is_object) {
        e["settings"] = json!({});
    }
    e
}

/// Every agent: one per shipped driver (unless `agents.yaml` changes it),
/// then `agents.yaml`'s own, as `(name, entry)`.
fn all_agents() -> Result<Vec<(String, Value)>, HostError> {
    let doc = read_agents_doc()?;
    let mine = doc["agents"].as_object().cloned().unwrap_or_default();
    let mut out: Vec<(String, Value)> = SHIPPED
        .iter()
        .map(|(n, _)| (n.to_string(), complete(n, mine.get(*n))))
        .collect();
    for (n, e) in &mine {
        if !SHIPPED.iter().any(|(s, _)| s == n) {
            out.push((n.clone(), complete(n, Some(e))));
        }
    }
    Ok(out)
}

/// One agent's entry and its driver.
pub(crate) fn agent(name: &str) -> Result<(Value, Value), HostError> {
    let (_, entry) = all_agents()?
        .into_iter()
        .find(|(n, _)| n == name)
        .ok_or_else(|| {
            let names: Vec<String> = all_agents()
                .unwrap_or_default()
                .into_iter()
                .map(|(n, _)| n)
                .collect();
            HostError::Invalid(format!("no agent {name:?} (there's {})", names.join(", ")))
        })?;
    let d = driver(entry["driver"].as_str().unwrap_or(name))?;
    Ok((entry, d))
}

/// `billing` as written: `signin`, or the key it bills (`anthropic#work`).
fn billing_text(b: &Value) -> String {
    b.get("key")
        .and_then(Value::as_str)
        .map(String::from)
        .unwrap_or_else(|| "signin".into())
}

/// What an agent looks like in a listing.
fn describe(name: &str, entry: &Value, d: &Value) -> Value {
    json!({
        "name": name,
        "driver": entry["driver"],
        "title": d.get("title").cloned().unwrap_or(Value::from(name)),
        "kind": d["kind"],
        "shipped": SHIPPED.iter().any(|(s, _)| *s == name),
        "command": entry.get("command").cloned().unwrap_or_else(|| d["command"].clone()),
        "model": entry.get("model").cloned().unwrap_or(Value::Null),
        "billing": billing_text(&entry["billing"]),
        "settings": entry["settings"],
        "models": d.get("models").cloned().unwrap_or_else(|| json!([])),
        "keys": d.get("keys").cloned().unwrap_or_else(|| json!({})),
        "setup": d["setup"],
    })
}

/// [`describe`], and whether its CLI is installed and signed in (its own
/// free checks).
async fn agent_row(name: &str, entry: &Value, d: &Value) -> Value {
    let mut row = describe(name, entry, d);
    {
        let env_remove: Vec<String> = d
            .pointer("/env/remove")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let argv = |k: &str| -> Vec<String> {
            d.pointer(&format!("/detect/{k}"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        };
        // Installed: its command is there (an ACP agent can't just be run:
        // it waits for messages) and its version check passes.
        let program = row["command"][0].as_str().unwrap_or_default().to_string();
        let version = if run::on_path(&program) {
            run::probe(&argv("version"), &env_remove).await
        } else {
            None
        };
        let signed_in = match (&version, argv("signed_in")) {
            (Some(_), a) if !a.is_empty() => Some(run::probe(&a, &env_remove).await.is_some()),
            _ => None,
        };
        row["installed"] = Value::from(version.is_some());
        row["version"] = version.map(Value::from).unwrap_or(Value::Null);
        row["signed_in"] = signed_in.map(Value::from).unwrap_or(Value::Null);
    }
    row
}

/// The agents, each with whether its CLI is installed and signed in (its
/// version and sign-in checks: free, nothing is changed): `[{name, driver,
/// title, kind, shipped, command, model, billing, settings, models, keys,
/// setup, installed, version, signed_in}]`.
pub async fn list_agents() -> Result<Vec<Value>, HostError> {
    let mut out = Vec::new();
    for (name, entry) in all_agents()? {
        let d = driver(entry["driver"].as_str().unwrap_or(&name))?;
        out.push(agent_row(&name, &entry, &d).await);
    }
    Ok(out)
}

/// One agent, as [`list_agents`] shows it.
pub async fn show_agent(name: &str) -> Result<Value, HostError> {
    let (entry, d) = agent(name)?;
    Ok(agent_row(name, &entry, &d).await)
}

/// A billing value: `signin`, or a provider key (`anthropic#work`, or
/// `anthropic` for its default key) the driver can take, as `{key: …}`.
pub(crate) fn parse_billing(v: &Value, d: &Value) -> Result<Value, HostError> {
    let text = match v {
        Value::Null => return Ok(Value::from("signin")),
        Value::String(s) => s.trim().to_string(),
        Value::Object(o) => o
            .get("key")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        _ => String::new(),
    };
    if text == "signin" {
        return Ok(Value::from("signin"));
    }
    let (provider, key) = config::split_key_arg(&text, None)?;
    let takes = d.get("keys").and_then(Value::as_object);
    if provider.is_empty() || !takes.is_some_and(|k| k.contains_key(&provider)) {
        let names: Vec<String> = takes
            .map(|k| k.keys().cloned().collect())
            .unwrap_or_default();
        return Err(HostError::Invalid(format!(
            "billing is signin or a provider key the agent can use ({}), not {text:?}",
            if names.is_empty() {
                "it takes none".to_string()
            } else {
                names
                    .iter()
                    .map(|n| format!("{n}#KEY"))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        )));
    }
    Ok(json!({ "key": match key {
        Some(k) => format!("{provider}#{k}"),
        None => provider,
    } }))
}

/// Check settings against the driver's (`settings: {name: {type, enum?}}`).
pub(crate) fn check_settings(d: &Value, settings: &Map<String, Value>) -> Result<(), HostError> {
    let known = d.get("settings").and_then(Value::as_object);
    for (k, v) in settings {
        let Some(spec) = known.and_then(|m| m.get(k)) else {
            let names: Vec<&str> = known
                .map(|m| m.keys().map(String::as_str).collect())
                .unwrap_or_default();
            return Err(HostError::Invalid(format!(
                "{} has no setting {k:?} (it has: {})",
                d["name"].as_str().unwrap_or("this agent"),
                if names.is_empty() {
                    "none".to_string()
                } else {
                    names.join(", ")
                }
            )));
        };
        let ok = match spec["type"].as_str() {
            Some("number") => v.is_number(),
            Some("integer") => v.is_u64() || v.is_i64(),
            Some("boolean") => v.is_boolean(),
            _ => v.is_string(),
        } && spec
            .get("enum")
            .and_then(Value::as_array)
            .is_none_or(|e| e.contains(v));
        if !ok {
            return Err(HostError::Invalid(format!(
                "{k} is {}{}, not {v}",
                spec["type"].as_str().unwrap_or("string"),
                spec.get("enum")
                    .map(|e| format!(" (one of {e})"))
                    .unwrap_or_default()
            )));
        }
    }
    Ok(())
}

/// Apply `patch` (`{driver?, command?, model?, billing?, settings?}`;
/// `null` removes a value, a setting's `null` removes that setting) to an
/// agent's entry as written, checking it.
fn patched(entry: &mut Map<String, Value>, patch: &Value) -> Result<(), HostError> {
    let Some(p) = patch.as_object() else {
        return Err(HostError::Invalid(
            "an agent's changes are an object".into(),
        ));
    };
    for k in p.keys() {
        if !["driver", "command", "model", "billing", "settings"].contains(&k.as_str()) {
            return Err(HostError::Invalid(format!(
                "an agent has driver, command, model, billing and settings, not {k:?}"
            )));
        }
    }
    if let Some(v) = p.get("driver") {
        let name = v
            .as_str()
            .ok_or_else(|| HostError::Invalid("driver is a driver's name".into()))?;
        driver(name)?;
        entry.insert("driver".into(), v.clone());
    }
    match p.get("command") {
        Some(Value::Null) => {
            entry.remove("command");
        }
        Some(v) => {
            let ok = v.as_array().is_some_and(|a| {
                !a.is_empty() && a.iter().all(|x| x.as_str().is_some_and(|s| !s.is_empty()))
            });
            if !ok {
                return Err(HostError::Invalid(
                    "command is the program and its arguments, as a list".into(),
                ));
            }
            entry.insert("command".into(), v.clone());
        }
        None => {}
    }
    match p.get("model") {
        Some(Value::Null) => {
            entry.remove("model");
        }
        Some(Value::String(m)) if !m.trim().is_empty() => {
            entry.insert("model".into(), Value::from(m.trim()));
        }
        Some(v) => return Err(HostError::Invalid(format!("model is a name, not {v}"))),
        None => {}
    }
    let name = entry
        .get("driver")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let d = driver(&name)?;
    if let Some(v) = p.get("billing") {
        match parse_billing(v, &d)? {
            b if b == "signin" => {
                entry.remove("billing");
            }
            b => {
                entry.insert("billing".into(), b);
            }
        }
    }
    match p.get("settings") {
        Some(Value::Null) => {
            entry.remove("settings");
        }
        Some(Value::Object(changes)) => {
            let mut s = entry
                .get("settings")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            for (k, v) in changes {
                if v.is_null() {
                    s.remove(k);
                } else {
                    s.insert(k.clone(), v.clone());
                }
            }
            check_settings(&d, &s)?;
            if s.is_empty() {
                entry.remove("settings");
            } else {
                entry.insert("settings".into(), Value::Object(s));
            }
        }
        Some(v) => {
            return Err(HostError::Invalid(format!(
                "settings is an object, not {v}"
            )))
        }
        None => {}
    }
    Ok(())
}

/// Change an agent (see [`patched`]); a shipped one is written to
/// `agents.yaml` with just what differs. Returns it, as [`list_agents`]
/// shows it (without the install checks).
pub fn set_agent(name: &str, patch: &Value) -> Result<Value, HostError> {
    agent(name)?;
    let mut doc = read_agents_doc()?;
    let agents = doc["agents"].as_object_mut().unwrap();
    let mut entry = agents
        .get(name)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if !entry.contains_key("driver") {
        entry.insert("driver".into(), complete(name, None)["driver"].clone());
    }
    patched(&mut entry, patch)?;
    if SHIPPED.iter().any(|(s, _)| *s == name) && entry.get("driver") == Some(&Value::from(name)) {
        // A shipped agent's own driver goes without saying.
        entry.remove("driver");
    }
    if entry.is_empty() {
        agents.remove(name);
    } else {
        agents.insert(name.to_string(), Value::Object(entry));
    }
    write_agents_doc(doc)?;
    let (e, d) = agent(name)?;
    Ok(describe(name, &e, &d))
}

/// Add an agent of your own on `driver` (with `patch`, as [`set_agent`]).
pub fn add_agent(name: &str, driver_name: &str, patch: &Value) -> Result<Value, HostError> {
    check_name("agent", name)?;
    if all_agents()?.iter().any(|(n, _)| n == name) {
        return Err(HostError::Invalid(format!(
            "there's an agent {name:?} already (lexi agents set {name} … changes it)"
        )));
    }
    driver(driver_name)?;
    let mut entry = Map::new();
    entry.insert("driver".into(), Value::from(driver_name));
    if !patch.is_null() {
        patched(&mut entry, patch)?;
    }
    let mut doc = read_agents_doc()?;
    doc["agents"]
        .as_object_mut()
        .unwrap()
        .insert(name.to_string(), Value::Object(entry));
    write_agents_doc(doc)?;
    let (e, d) = agent(name)?;
    Ok(describe(name, &e, &d))
}

/// Remove an agent of yours, or put a shipped one back to its defaults:
/// `{agent, removed, reset}`.
pub fn remove_agent(name: &str) -> Result<Value, HostError> {
    agent(name)?;
    let shipped = SHIPPED.iter().any(|(s, _)| *s == name);
    let mut doc = read_agents_doc()?;
    let had = doc["agents"]
        .as_object_mut()
        .unwrap()
        .remove(name)
        .is_some();
    if shipped && !had {
        return Err(HostError::Invalid(format!(
            "{name} is a shipped agent with its default settings: there's nothing to remove"
        )));
    }
    write_agents_doc(doc)?;
    Ok(json!({ "agent": name, "removed": !shipped, "reset": shipped }))
}

/// How many agent runs go at once in this process (`agents_parallel` in
/// config.json, default 2); the rest wait.
pub const DEFAULT_AGENTS_PARALLEL: u64 = 2;

pub(crate) fn agents_parallel() -> usize {
    config::load_config()
        .ok()
        .and_then(|c| c.get("agents_parallel").and_then(config::whole_number))
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT_AGENTS_PARALLEL) as usize
}

/// The folders of yours agents may work in (`trusted_folders` in
/// config.json), as real paths; a folder inside one is trusted too.
pub fn trusted_folders() -> Result<Vec<String>, HostError> {
    Ok(config::load_config()?
        .get("trusted_folders")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(String::from))
        .collect())
}

/// Whether agents may work in the folder at `path` (as typed: `~/proj`,
/// relative): it, or a folder it's in, is trusted.
pub fn is_trusted(path: &str) -> Result<bool, HostError> {
    Ok(path_trusted(&real_folder(path)?))
}

/// [`is_trusted`] for a real path.
pub(crate) fn path_trusted(folder: &std::path::Path) -> bool {
    // Lexi's own worktrees (efforts', `worktrees/` in its home) are made only
    // for repositories you've trusted.
    let own = config::lexi_home().join("worktrees");
    let own = real_path(&own).unwrap_or(own);
    folder.starts_with(&own)
        || trusted_folders()
            .unwrap_or_default()
            .iter()
            .any(|t| folder.starts_with(t))
}

fn real_folder(path: &str) -> Result<PathBuf, HostError> {
    let p = tasks::expand_home(path.trim());
    let real = tasks::real_path(&p)
        .map_err(|_| HostError::Invalid(format!("{} isn't a folder", p.display())))?;
    if !real.is_dir() {
        return Err(HostError::Invalid(format!(
            "{} isn't a folder",
            p.display()
        )));
    }
    Ok(real)
}

fn save_trusted(list: Vec<String>) -> Result<Vec<String>, HostError> {
    let mut m = Map::new();
    m.insert("trusted_folders".into(), json!(list));
    config::set_config(&m)?;
    Ok(list)
}

/// Let agents work in `path` (and the folders in it): asked once per
/// folder, before a task first reads it or works in a copy of it. Returns
/// the trusted folders.
pub fn trust_folder(path: &str) -> Result<Vec<String>, HostError> {
    let real = real_folder(path)?.to_string_lossy().to_string();
    let mut list = trusted_folders()?;
    if !list.contains(&real) {
        list.push(real);
    }
    save_trusted(list)
}

/// Stop trusting `path` (as it was trusted). Returns the trusted folders.
pub fn untrust_folder(path: &str) -> Result<Vec<String>, HostError> {
    let real = real_folder(path)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| path.trim().to_string());
    let mut list = trusted_folders()?;
    if !list.contains(&real) {
        return Err(HostError::Invalid(format!("{real} isn't a trusted folder")));
    }
    list.retain(|t| *t != real);
    save_trusted(list)
}
