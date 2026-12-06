//! `effort` — one change in a git repository of yours, made by a coding
//! agent in its own worktree and shipped as one pull request
//! (`docs/efforts-design.md`, step E1).

use serde_json::{json, Map, Value};

use super::agents::{ask, diffstat, ensure_trust, prompt_of, run_turn, timed, Turn};
use crate::cli::EffortCmd;
use crate::output::{scalar, table, Io};

use lexi_host::efforts;

pub(crate) async fn run(io: &mut Io<'_>, repo: Option<String>, cmd: EffortCmd) -> u8 {
    let repo = repo.unwrap_or_else(|| ".".to_string());
    match cmd {
        EffortCmd::Start {
            text,
            base,
            agent,
            model,
            key,
            set,
            system,
            yes,
            no_run,
            timeout,
        } => {
            let goal = match prompt_of(io, &text) {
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
            let shown = std::fs::canonicalize(&repo)
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|_| repo.clone());
            let trust = match ensure_trust(io, Some(&shown), yes, true) {
                Ok(t) => t,
                Err(code) => return code,
            };
            let spec = json!({
                "repo": repo,
                "goal": goal,
                "base": base,
                "agent": agent,
                "model": model,
                "key": key,
                "settings": settings,
                "system": system,
                "trust": trust,
            });
            let e = match efforts::start_effort(&spec) {
                Ok(e) => e,
                Err(err) => return io.fail(err),
            };
            if no_run {
                return io.result(
                    format!(
                        "Started {} (from {}): lexi effort implement runs {}.",
                        scalar(e.get("name")),
                        scalar(e["base"].get("branch")),
                        scalar(e["attempts"][0].get("agent"))
                    ),
                    e,
                );
            }
            if !io.json {
                let _ = writeln!(
                    io.err,
                    "Effort {}: {} works on {}, from {}.",
                    scalar(e.get("name")),
                    scalar(e["attempts"][0].get("agent")),
                    scalar(e["attempts"][0].get("branch")),
                    scalar(e["base"].get("branch"))
                );
            }
            let turn = Turn::Effort {
                repo,
                name: e["name"].as_str().map(String::from),
                agent: None,
                prompt: None,
            };
            timed(timeout, run_turn(io, turn)).await
        }
        EffortCmd::Implement { effort, timeout } => {
            let turn = Turn::Effort {
                repo,
                name: effort,
                agent: None,
                prompt: None,
            };
            timed(timeout, run_turn(io, turn)).await
        }
        EffortCmd::Continue {
            text,
            effort,
            agent,
            timeout,
        } => {
            let prompt = match prompt_of(io, &text) {
                Ok(p) => p,
                Err(code) => return code,
            };
            let turn = Turn::Effort {
                repo,
                name: effort,
                agent,
                prompt: Some(prompt),
            };
            timed(timeout, run_turn(io, turn)).await
        }
        EffortCmd::List => match efforts::list_efforts(&repo) {
            Ok(list) => {
                let rows = list
                    .iter()
                    .map(|e| {
                        vec![
                            scalar(e.get("name")),
                            scalar(e.get("status")),
                            e["agents"]
                                .as_array()
                                .map(|a| {
                                    a.iter()
                                        .map(|x| scalar(Some(x)))
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                })
                                .unwrap_or_default(),
                            scalar(e.get("base")),
                            e["pr"]["number"]
                                .as_u64()
                                .map(|n| format!("#{n}"))
                                .unwrap_or_else(|| "—".into()),
                            scalar(e.get("goal")).chars().take(50).collect(),
                        ]
                    })
                    .collect();
                let human = if list.is_empty() {
                    "No efforts in this repository yet: lexi effort start \"the change you want\"."
                        .to_string()
                } else {
                    table(
                        "Efforts",
                        &["Effort", "Status", "Agents", "Base", "PR", "Goal"],
                        rows,
                    )
                };
                io.result(human, Value::Array(list))
            }
            Err(e) => io.fail(e),
        },
        EffortCmd::Show { name } => match efforts::get_effort(&repo, name.as_deref()) {
            Ok(e) => io.result(effort_text(&e), e),
            Err(e) => io.fail(e),
        },
        EffortCmd::Ship {
            effort,
            agent,
            keep_commits,
            title,
            body,
            branch,
            remote,
            no_pr,
            draft,
            dry_run,
            yes,
        } => {
            let mut spec = json!({
                "agent": agent,
                "squash": !keep_commits,
                "title": title,
                "body": body,
                "branch": branch,
                "remote": remote,
                "pr": !no_pr,
                "draft": draft,
                "dry_run": true,
            });
            let plan = match efforts::ship(&repo, effort.as_deref(), &spec) {
                Ok(p) => p,
                Err(e) => return io.fail(e),
            };
            if dry_run {
                return io.result(format!("Would {}", plan_text(&plan)), plan);
            }
            if !yes {
                let question = format!("{}\n{}? [y/N] ", plan_details(&plan), push_question(&plan));
                match ask(io, &question) {
                    Some(true) => {}
                    Some(false) => return io.fail("Not shipped: nothing was pushed."),
                    None => {
                        return io.fail(
                            "shipping pushes to your remote: pass --yes (lexi effort ship --dry-run says what it would do)",
                        )
                    }
                }
            }
            spec["dry_run"] = Value::Bool(false);
            match efforts::ship(&repo, effort.as_deref(), &spec) {
                Ok(r) => {
                    for w in r["warnings"].as_array().into_iter().flatten() {
                        let _ = writeln!(io.err, "warning: {}", scalar(Some(w)));
                    }
                    io.result(shipped_text(&r), r)
                }
                Err(e) => io.fail(e),
            }
        }
        EffortCmd::Close { name, keep, yes } => {
            let e = match efforts::get_effort(&repo, name.as_deref()) {
                Ok(e) => e,
                Err(e) => return io.fail(e),
            };
            let ename = scalar(e.get("name"));
            let unshipped = e["shipped"].as_array().is_none_or(Vec::is_empty);
            if unshipped && !yes {
                let question = format!(
                    "Close {ename}? Nothing of it has been shipped: its branches ({}) are deleted, unless you --keep them. [y/N] ",
                    branches(&e).join(", ")
                );
                match ask(io, &question) {
                    Some(true) => {}
                    Some(false) => return io.fail(format!("Not closed: {ename} is as it was.")),
                    None => {
                        return io.fail(format!(
                            "nothing of {ename} has been shipped: pass --yes to close it anyway (or --keep BRANCH)"
                        ))
                    }
                }
            }
            match efforts::close_effort(&repo, Some(&ename), &keep) {
                Ok(e) => {
                    let mut human = format!("Closed {ename}: its worktrees are gone");
                    let gone: Vec<String> = branches(&e)
                        .into_iter()
                        .filter(|b| !keep.contains(b))
                        .collect();
                    if !gone.is_empty() {
                        human.push_str(&format!(", and its branches {}", gone.join(", ")));
                    }
                    human.push('.');
                    if !keep.is_empty() {
                        human.push_str(&format!(" Kept {}.", keep.join(", ")));
                    }
                    if let Some(b) = e["shipped"]
                        .as_array()
                        .and_then(|s| s.last())
                        .and_then(|s| s["branch"].as_str())
                    {
                        human.push_str(&format!(" The pull request's branch {b} stays."));
                    }
                    io.result(human, e)
                }
                Err(e) => io.fail(e),
            }
        }
        EffortCmd::Rm { names } => match efforts::remove_efforts(&repo, &names) {
            Ok(r) => {
                let n = names.len();
                io.result(
                    format!("Deleted {n} effort{}.", if n == 1 { "" } else { "s" }),
                    r,
                )
            }
            Err(e) => io.fail(e),
        },
    }
}

fn branches(e: &Value) -> Vec<String> {
    e["attempts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a["branch"].as_str().map(String::from))
        .collect()
}

fn short(c: Option<&Value>) -> String {
    scalar(c).chars().take(9).collect()
}

/// An effort, for `effort show`.
fn effort_text(e: &Value) -> String {
    let mut out = format!(
        "{} · {} · from {} ({})\nGoal: {}\n",
        scalar(e.get("name")),
        scalar(e.get("status")),
        scalar(e["base"].get("branch")),
        short(e["base"].get("commit")),
        scalar(e.get("goal")).trim()
    );
    for a in e["attempts"].as_array().into_iter().flatten() {
        let mut line = format!(
            "Attempt: {}{} on {}",
            scalar(a.get("agent")),
            a["model"]
                .as_str()
                .map(|m| format!(" ({m})"))
                .unwrap_or_default(),
            scalar(a.get("branch"))
        );
        if a["task"].is_null() {
            line.push_str(" — not started (lexi effort implement)");
        } else {
            line.push_str(&format!(
                " — {} turn(s), {} commit(s), {}",
                a["turns"].as_u64().unwrap_or(0),
                a["commits"].as_u64().unwrap_or(0),
                diffstat(a)
            ));
            if let Some(s) = a["status"].as_str() {
                line.push_str(&format!(", last turn {s}"));
            }
            if let Some(c) = a["cost_usd"].as_f64() {
                line.push_str(&format!(" · ~${c:.2}"));
            }
            line.push_str(&format!(
                "\n  task {} · worktree {}",
                scalar(a.get("task")),
                scalar(a.get("worktree"))
            ));
        }
        out.push_str(&line);
        out.push('\n');
    }
    for s in e["shipped"].as_array().into_iter().flatten() {
        out.push_str(&format!(
            "Shipped: {} to {}{} ({}, {}){}\n",
            short(s.get("commit")),
            scalar(s.get("remote")),
            format_args!("/{}", scalar(s.get("branch"))),
            diffstat(s),
            if s["squash"] == true {
                "squashed"
            } else {
                "its commits"
            },
            s["pr"]["url"]
                .as_str()
                .map(|u| format!(" — {u}"))
                .unwrap_or_default()
        ));
    }
    out.trim_end().to_string()
}

/// What shipping does, after "Would …" / as a question.
fn push_question(p: &Value) -> String {
    let branch = scalar(p.get("branch"));
    let remote = scalar(p.get("remote"));
    match &p["pr"] {
        Value::String(s) if s == "new" => format!(
            "Push {branch} to {remote} and open a pull request into {}",
            scalar(p.get("base"))
        ),
        Value::Object(pr) => format!(
            "Push {branch} to {remote}, updating {}",
            pr.get("url")
                .and_then(Value::as_str)
                .unwrap_or("its pull request")
        ),
        _ => format!("Push {branch} to {remote}"),
    }
}

fn plan_details(p: &Value) -> String {
    format!(
        "{}'s work: {} commit(s), {} ({}) — {}\nTitle: {}",
        scalar(p.get("agent")),
        p["commits"].as_u64().unwrap_or(0),
        diffstat(p),
        p["paths"]
            .as_array()
            .map(|a| a
                .iter()
                .take(8)
                .map(|x| scalar(Some(x)))
                .collect::<Vec<_>>()
                .join(", "))
            .unwrap_or_default(),
        if p["squash"] == true {
            "as one commit by you, with the agent as co-author"
        } else {
            "as its commits"
        },
        scalar(p.get("title"))
    )
}

fn plan_text(p: &Value) -> String {
    let mut q = push_question(p);
    if let Some(first) = q.get(..1) {
        q = format!("{}{}", first.to_lowercase(), &q[1..]);
    }
    format!("{q}.\n{}\n\n{}", plan_details(p), scalar(p.get("body")))
}

fn shipped_text(r: &Value) -> String {
    let mut s = format!(
        "Pushed {} to {} ({}).",
        scalar(r.get("branch")),
        scalar(r.get("remote")),
        diffstat(r)
    );
    match r["pr"]["url"].as_str() {
        Some(u) => s.push_str(&format!(" Pull request: {u}")),
        None if r["warnings"].as_array().is_some_and(|w| !w.is_empty()) => {
            s.push_str(" No pull request was opened (see the warning): lexi effort ship opens it.")
        }
        None => {}
    }
    s
}
