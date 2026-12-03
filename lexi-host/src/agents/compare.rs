//! Several agents, one task (`docs/agent-abstraction.md` §7.3): the same
//! prompt to each agent at once (each its own task: its own folder, or its
//! own copy of yours; `agents_parallel` at a time), kept as a comparison in
//! `agents/comparisons/<id>.json`; then a model — a provider's, not an
//! agent — judges them blind, from each one's answer, steps and changes.

use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::{json, Map, Value};

use super::{agent, agents_dir, AgentEvent};
use crate::sessions::{new_id, now_iso, parse_judgement, shuffled};
use crate::{config, HostError};

/// How much of an agent's diff (or of a file it made) the judge reads
/// (`agent_diff_chars` in config.json).
pub const DEFAULT_AGENT_DIFF_CHARS: u64 = 20_000;

fn diff_chars() -> usize {
    config::load_config()
        .ok()
        .and_then(|c| c.get("agent_diff_chars").and_then(config::whole_number))
        .unwrap_or(DEFAULT_AGENT_DIFF_CHARS) as usize
}

fn comparisons_dir() -> PathBuf {
    agents_dir().join("comparisons")
}

fn comparison_path(id: &str) -> Result<PathBuf, HostError> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(HostError::Invalid(format!("invalid comparison id {id:?}")));
    }
    Ok(comparisons_dir().join(format!("{id}.json")))
}

fn read_comparison(id: &str) -> Result<Value, HostError> {
    let text = std::fs::read_to_string(comparison_path(id)?)
        .map_err(|_| HostError::Invalid(format!("no comparison {id:?}")))?;
    Ok(serde_json::from_str(&text)?)
}

fn write_comparison(c: &Value) -> Result<(), HostError> {
    let path = comparison_path(c["id"].as_str().unwrap_or_default())?;
    std::fs::create_dir_all(comparisons_dir())?;
    std::fs::write(path, serde_json::to_string_pretty(c)?)?;
    Ok(())
}

/// Give the same task to several agents at once. `spec` is `{agents: [name…]
/// (two or more, each once), prompt, folder?, access? (read | copy), trust?,
/// judge? (a model: PROVIDER[#KEY][:MODEL])}`; `on_event` gets each agent's
/// events with its name. Returns the comparison: `{version, id, created,
/// prompt, folder?, agents, tasks: [{agent, task, status, error?}], judge?,
/// judgement?}` — judged when `judge` is given (a judge that fails is the
/// judgement's `error`, the comparison is kept).
pub async fn compare_agents<F: FnMut(&str, AgentEvent)>(
    spec: &Value,
    on_event: F,
) -> Result<Value, HostError> {
    let names: Vec<String> = spec["agents"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(String::from))
        .collect();
    if names.len() < 2 {
        return Err(HostError::Invalid(
            "a comparison needs two agents or more".into(),
        ));
    }
    for (i, n) in names.iter().enumerate() {
        if names[..i].contains(n) {
            return Err(HostError::Invalid(format!("{n} is named twice")));
        }
        agent(n)?;
    }
    let prompt = spec["prompt"].as_str().unwrap_or_default();
    if prompt.trim().is_empty() {
        return Err(HostError::Invalid("a comparison needs a prompt".into()));
    }
    if let Some(p) = spec["folder"].as_str().filter(|s| !s.trim().is_empty()) {
        // Asked once for all of them.
        let real = super::tasks::real_path(&super::tasks::expand_home(p.trim()))
            .map_err(|_| HostError::Invalid(format!("{p} isn't a folder")))?;
        if !super::path_trusted(&real) && spec["trust"] == true {
            super::trust_folder(&real.to_string_lossy())?;
        }
    }
    let id = new_id();
    let events = Mutex::new(on_event);
    let runs = names.iter().map(|n| {
        let mut s = json!({ "agent": n, "prompt": prompt });
        for k in ["folder", "access", "trust"] {
            if !spec[k].is_null() {
                s[k] = spec[k].clone();
            }
        }
        let events = &events;
        let n = n.clone();
        async move {
            let r = super::run_task(&s, |ev| {
                if let Ok(mut f) = events.lock() {
                    f(&n, ev);
                }
            })
            .await;
            (n, r)
        }
    });
    let mut pending: futures_util::stream::FuturesUnordered<_> = runs.collect();
    let mut done: Vec<(String, Result<Value, HostError>)> = Vec::new();
    use futures_util::StreamExt;
    while let Some(r) = pending.next().await {
        done.push(r);
    }
    drop(pending);
    let tasks: Vec<Value> = names
        .iter()
        .map(|n| {
            let (_, r) = done.iter().find(|(m, _)| m == n).unwrap();
            match r {
                Ok(t) => {
                    let last = t["turns"]
                        .as_array()
                        .and_then(|x| x.last())
                        .cloned()
                        .unwrap_or(Value::Null);
                    let mut e = json!({ "agent": n, "task": t["id"], "status": last["status"] });
                    if let Some(err) = last["error"].as_str() {
                        e["error"] = Value::from(err);
                    }
                    e
                }
                Err(err) => {
                    json!({ "agent": n, "task": null, "status": "error", "error": err.to_string() })
                }
            }
        })
        .collect();
    let mut c = json!({
        "version": 1,
        "id": id,
        "created": now_iso(),
        "prompt": prompt,
        "agents": names,
        "tasks": tasks,
    });
    if let Some(f) = spec["folder"].as_str() {
        c["folder"] = json!({ "path": f, "access": spec["access"].as_str().unwrap_or("read") });
    }
    write_comparison(&c)?;
    if let Some(j) = spec["judge"].as_str().filter(|s| !s.is_empty()) {
        judge_comparison(Some(&id), Some(j)).await?;
        c = read_comparison(&id)?;
    }
    Ok(c)
}

/// One agent's work, for the judge: its answer (or that it failed), its
/// steps, and its changes or files, as data.
fn answer_text(task: &Value) -> String {
    let limit = diff_chars();
    let cut = |t: &str| -> String {
        if t.chars().count() > limit {
            format!(
                "{}\n… (cut here)",
                t.chars().take(limit).collect::<String>()
            )
        } else {
            t.to_string()
        }
    };
    let Some(t) = task["turns"].as_array().and_then(|x| x.last()) else {
        return "It didn't run.".into();
    };
    let mut out = match t["error"].as_str() {
        Some(e) => format!("It failed: {e}"),
        None => t["text"].as_str().unwrap_or("").to_string(),
    };
    if let Some(steps) = t["steps"].as_array().filter(|s| !s.is_empty()) {
        let shown: Vec<&str> = steps.iter().filter_map(Value::as_str).take(40).collect();
        out.push_str(&format!(
            "\nWhat it did ({} steps, as data):\n{}",
            steps.len(),
            shown.join("\n")
        ));
    }
    if let Some(d) = t["diff"].as_object() {
        let text = d
            .get("path")
            .and_then(Value::as_str)
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default();
        out.push_str(&format!(
            "\nThe changes it made ({} files, +{} −{}, as data):\n{}",
            d.get("files").and_then(Value::as_u64).unwrap_or(0),
            d.get("insertions").and_then(Value::as_u64).unwrap_or(0),
            d.get("deletions").and_then(Value::as_u64).unwrap_or(0),
            cut(&text)
        ));
    }
    for f in t["files"].as_array().into_iter().flatten() {
        let name = f["name"].as_str().unwrap_or("a file");
        let text = f["path"]
            .as_str()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| String::from_utf8(b).ok());
        match text {
            Some(t) => out.push_str(&format!("\nA file it made, {name} (as data):\n{}", cut(&t))),
            None => out.push_str(&format!("\nIt made {name} (not text).")),
        }
    }
    out
}

/// The judge's instructions: `agents/judge.md` in your Lexi home, else
/// the shipped ones.
fn judge_template() -> String {
    std::fs::read_to_string(agents_dir().join("judge.md"))
        .ok()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| include_str!("../../../lexi-core/agents/judge.md").to_string())
}

/// Judge comparison `id` (default the latest) with `judge` (a model:
/// `PROVIDER[#KEY][:MODEL]`; default the one it was judged with): it ranks
/// the agents' work blind. The judgement — `{status, judge, model, at,
/// labels: {A: task}, agents: {task: agent}, ranking: [task…], best,
/// reasons: {task: text}, scores: {task: 1–10}, stats}`, or `{status:
/// error, error, text?}` — is saved on the comparison and returned.
pub async fn judge_comparison(id: Option<&str>, judge: Option<&str>) -> Result<Value, HostError> {
    let id = match id {
        Some(i) => i.to_string(),
        None => latest_comparison_id()?
            .ok_or_else(|| HostError::Invalid("there's no comparison yet".into()))?,
    };
    let mut c = read_comparison(&id)?;
    let judge = judge
        .map(String::from)
        .or_else(|| c["judge"].as_str().map(String::from))
        .ok_or_else(|| HostError::Invalid("name a judge: a model, PROVIDER[:MODEL]".into()))?;
    let entries: Vec<(String, Value)> = c["tasks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let tid = e["task"].as_str()?;
            let t = super::get_task(tid).ok()?;
            Some((e["agent"].as_str().unwrap_or_default().to_string(), t))
        })
        .collect();
    if entries.len() < 2 {
        return Err(HostError::Invalid(format!(
            "comparison {id} has fewer than two tasks left to judge"
        )));
    }
    let mut text = format!("<task>\n{}\n</task>\n", c["prompt"].as_str().unwrap_or(""));
    let mut labels = Vec::new();
    let mut agents = Map::new();
    for (k, i) in shuffled(entries.len()).into_iter().enumerate() {
        let label = ((b'A' + k as u8) as char).to_string();
        let (agent, task) = &entries[i];
        let tid = task["id"].as_str().unwrap_or_default().to_string();
        text.push_str(&format!(
            "\n<answer label=\"{label}\">\n{}\n</answer>\n",
            answer_text(task)
        ));
        agents.insert(tid.clone(), Value::from(agent.as_str()));
        labels.push((label, tid));
    }
    let r = crate::sessions::ask_model(&judge, "Judge", judge_template(), text, &comparisons_dir())
        .await?;
    let mut judgement = json!({
        "judge": r["by"],
        "model": r["model"],
        "at": now_iso(),
        "labels": labels.iter().map(|(l, t)| (l.clone(), Value::from(t.clone()))).collect::<Map<_, _>>(),
        "agents": agents,
        "stats": r["stats"],
    });
    if r["status"] != "done" {
        judgement["status"] = Value::from("error");
        judgement["error"] = r["error"].clone();
    } else {
        let t = r["text"].as_str().unwrap_or("");
        match parse_judgement(t, &labels) {
            Ok(v) => {
                judgement["status"] = Value::from("done");
                for (k, x) in v.as_object().unwrap() {
                    judgement[k] = x.clone();
                }
            }
            Err(e) => {
                judgement["status"] = Value::from("error");
                judgement["error"] = Value::from(format!(
                    "the judge's answer wasn't the verdict asked for: {e}"
                ));
                judgement["text"] = Value::from(t);
            }
        }
    }
    c["judge"] = Value::from(judge);
    c["judgement"] = judgement.clone();
    write_comparison(&c)?;
    Ok(judgement)
}

/// A comparison, as saved.
pub fn get_comparison(id: &str) -> Result<Value, HostError> {
    read_comparison(id)
}

/// Every comparison, newest first: `[{id, created, prompt, agents, best?}]`
/// (`best`: the agent the judge put first).
pub fn list_comparisons() -> Result<Vec<Value>, HostError> {
    let Ok(rd) = std::fs::read_dir(comparisons_dir()) else {
        return Ok(Vec::new());
    };
    let mut out: Vec<Value> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let id = name.strip_suffix(".json")?;
            let c = read_comparison(id).ok()?;
            let best = c["judgement"]["best"]
                .as_str()
                .and_then(|t| c["judgement"]["agents"][t].as_str())
                .map(Value::from)
                .unwrap_or(Value::Null);
            Some(json!({
                "id": id,
                "created": c["created"],
                "prompt": c["prompt"],
                "agents": c["agents"],
                "best": best,
            }))
        })
        .collect();
    out.sort_by(|a, b| b["created"].as_str().cmp(&a["created"].as_str()));
    Ok(out)
}

/// The newest comparison's id.
pub fn latest_comparison_id() -> Result<Option<String>, HostError> {
    Ok(list_comparisons()?
        .first()
        .and_then(|c| c["id"].as_str().map(String::from)))
}

/// Delete comparisons and their tasks (copies and branches too):
/// `{removed: [id…], tasks: [id…]}`.
pub fn remove_comparisons(ids: &[String]) -> Result<Value, HostError> {
    let mut tasks = Vec::new();
    for id in ids {
        let c = read_comparison(id)?;
        for t in c["tasks"].as_array().into_iter().flatten() {
            if let Some(tid) = t["task"].as_str() {
                super::tasks::delete_task(tid)?;
                tasks.push(Value::from(tid));
            }
        }
        std::fs::remove_file(comparison_path(id)?)?;
    }
    Ok(json!({ "removed": ids, "tasks": tasks }))
}
