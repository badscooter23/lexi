//! `effort` — one change in a git repository of yours, made by one coding
//! agent or several competing, each in its own worktree, and shipped as one
//! pull request (`docs/efforts-design.md`, steps E1–E2).

use serde_json::{json, Map, Value};

use super::agents::{
    ask, diffstat, ensure_trust, prompt_of, run_turn, step_line, timed, EffortTurn, Turn,
};
use crate::cli::EffortCmd;
use crate::output::{dim, scalar, table, Io, EXIT_FAILURE, EXIT_OK};

use lexi_host::agents::AgentEvent;
use lexi_host::efforts;

/// `claude-code,codex` (empty: none named).
fn agent_list(s: &str) -> Vec<String> {
    s.split(',')
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect()
}

pub(crate) async fn run(io: &mut Io<'_>, repo: Option<String>, cmd: EffortCmd) -> u8 {
    let repo = repo.unwrap_or_else(|| ".".to_string());
    match cmd {
        EffortCmd::Start {
            text,
            base,
            agent,
            compete,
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
                "agents": compete.as_deref().map(agent_list).unwrap_or_default(),
                "compete": compete.is_some(),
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
            let attempts = e["attempts"].as_array().cloned().unwrap_or_default();
            let who = attempts
                .iter()
                .map(|a| format!("{} on {}", scalar(a.get("agent")), scalar(a.get("branch"))))
                .collect::<Vec<_>>()
                .join(", ");
            if no_run {
                return io.result(
                    format!(
                        "Started {} (from {}): {who}. lexi effort implement runs {}.",
                        scalar(e.get("name")),
                        scalar(e["base"].get("branch")),
                        if attempts.len() == 1 { "it" } else { "them" }
                    ),
                    e,
                );
            }
            if !io.json {
                let _ = writeln!(
                    io.err,
                    "Effort {}, from {}: {who}.",
                    scalar(e.get("name")),
                    scalar(e["base"].get("branch"))
                );
            }
            let name = e["name"].as_str().map(String::from);
            if attempts.len() == 1 {
                let turn = Turn::Effort {
                    repo,
                    name,
                    agent: attempts[0]["agent"].as_str().map(String::from),
                    kind: EffortTurn::Implement,
                };
                timed(timeout, run_turn(io, turn)).await
            } else {
                timed(timeout, run_many(io, repo, name, Many::Implement)).await
            }
        }
        EffortCmd::Implement { effort, timeout } => {
            let e = match efforts::get_effort(&repo, effort.as_deref()) {
                Ok(e) => e,
                Err(err) => return io.fail(err),
            };
            let waiting: Vec<String> = this_round(&e)
                .into_iter()
                .filter(|a| a["task"].is_null() && a["by_hand"] != true)
                .filter_map(|a| a["id"].as_str().map(String::from))
                .collect();
            let name = e["name"].as_str().map(String::from);
            if waiting.len() == 1 {
                let turn = Turn::Effort {
                    repo,
                    name,
                    agent: waiting.first().cloned(),
                    kind: EffortTurn::Implement,
                };
                timed(timeout, run_turn(io, turn)).await
            } else {
                timed(timeout, run_many(io, repo, name, Many::Implement)).await
            }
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
            let e = match efforts::get_effort(&repo, effort.as_deref()) {
                Ok(e) => e,
                Err(err) => return io.fail(err),
            };
            let started: Vec<String> = this_round(&e)
                .into_iter()
                .filter(|a| a["task"].is_string())
                .filter_map(|a| a["id"].as_str().map(String::from))
                .collect();
            let name = e["name"].as_str().map(String::from);
            if agent.is_some() || started.len() == 1 {
                let turn = Turn::Effort {
                    repo,
                    name,
                    agent: agent.or_else(|| started.first().cloned()),
                    kind: EffortTurn::Continue(prompt),
                };
                timed(timeout, run_turn(io, turn)).await
            } else {
                timed(timeout, run_many(io, repo, name, Many::Continue(prompt))).await
            }
        }
        EffortCmd::Round {
            text,
            effort,
            compete,
            no_comments,
            timeout,
        } => {
            let prompt = if text.is_empty() {
                None
            } else {
                match prompt_of(io, &text) {
                    Ok(p) => Some(p),
                    Err(code) => return code,
                }
            };
            let e = match efforts::get_effort(&repo, effort.as_deref()) {
                Ok(e) => e,
                Err(err) => return io.fail(err),
            };
            let spec = json!({
                "prompt": prompt,
                "comments": !no_comments,
                "compete": compete.is_some(),
                "agents": compete.as_deref().map(agent_list).unwrap_or_default(),
            });
            let name = e["name"].as_str().map(String::from);
            if compete.is_some() {
                timed(timeout, run_many(io, repo, name, Many::Round(spec))).await
            } else {
                let agent = e["result"]["attempt"]
                    .as_str()
                    .or(e["result"]["agent"].as_str())
                    .map(String::from)
                    .or_else(|| {
                        let now = this_round(&e);
                        (now.len() == 1)
                            .then(|| now[0]["id"].as_str().map(String::from))
                            .flatten()
                    });
                let turn = Turn::Effort {
                    repo,
                    name,
                    agent,
                    kind: EffortTurn::Round(spec),
                };
                timed(timeout, run_turn(io, turn)).await
            }
        }
        EffortCmd::Check {
            effort,
            command,
            agent,
            dry_run,
            yes,
        } => {
            let mut spec = json!({ "command": command, "agent": agent, "dry_run": true });
            let plan = match efforts::check_attempts(&repo, effort.as_deref(), &spec).await {
                Ok(p) => p,
                Err(e) => return io.fail(e),
            };
            let cmd = scalar(plan.get("command"));
            let source = scalar(plan.get("source"));
            if dry_run {
                return io.result(format!("The check: {cmd} ({source})."), plan);
            }
            if source.starts_with("detected") && !yes {
                let q = format!(
                    "Check each attempt with `{cmd}` ({source})? It runs in each attempt's worktree, on your machine, with the agents' changes. [y/N] "
                );
                match ask(io, &q) {
                    Some(true) => {}
                    Some(false) => {
                        return io.fail(
                            "Not checked: say how with --command \"…\" (it's remembered), or put check: in .lexi.yaml",
                        )
                    }
                    None => {
                        return io.fail(format!(
                            "the check `{cmd}` was {source}: pass --yes to run it, or --command \"…\""
                        ))
                    }
                }
            }
            spec["command"] = Value::from(cmd.clone());
            spec["dry_run"] = Value::Bool(false);
            if !io.json {
                let _ = writeln!(io.err, "{}", dim(&format!("› {cmd}"), io.color));
            }
            match efforts::check_attempts(&repo, effort.as_deref(), &spec).await {
                Ok(r) => {
                    let all_pass = r["checks"]
                        .as_array()
                        .is_some_and(|c| c.iter().all(|x| x["status"] == "pass"));
                    let code = io.result(checks_text(&r), r);
                    if all_pass {
                        code
                    } else {
                        EXIT_FAILURE
                    }
                }
                Err(e) => io.fail(e),
            }
        }
        EffortCmd::Judge { effort, judge } => {
            match efforts::judge_effort(&repo, effort.as_deref(), judge.as_deref()).await {
                Ok(j) => {
                    let ok = j["status"] == "done";
                    let code = io.result(judgement_text(&j), j);
                    if ok {
                        code
                    } else {
                        EXIT_FAILURE
                    }
                }
                Err(e) => io.fail(e),
            }
        }
        EffortCmd::Pick {
            agent,
            branch,
            effort,
        } => {
            let r = match (&agent, &branch) {
                (_, Some(b)) => efforts::use_branch(&repo, effort.as_deref(), b),
                (Some(a), None) => efforts::pick(&repo, effort.as_deref(), a),
                (None, None) => {
                    return io.fail("name the attempt (an agent, or synth), or --branch")
                }
            };
            match r {
                Ok(e) => {
                    let what = match (&agent, &branch) {
                        (_, Some(b)) => format!("your branch {b}"),
                        (Some(a), _) if a == "synth" => "the synthesis".to_string(),
                        (Some(a), _) => format!("{a}'s attempt"),
                        _ => String::new(),
                    };
                    io.result(
                        format!(
                            "Picked {what} ({}): lexi effort ship makes it the pull request.",
                            scalar(e["result"].get("branch"))
                        ),
                        e,
                    )
                }
                Err(e) => io.fail(e),
            }
        }
        EffortCmd::Review {
            effort,
            agents,
            timeout,
        } => {
            let spec = json!({ "agents": agents.as_deref().map(agent_list).unwrap_or_default() });
            let e = match efforts::get_effort(&repo, effort.as_deref()) {
                Ok(e) => e,
                Err(err) => return io.fail(err),
            };
            let name = e["name"].as_str().map(String::from);
            timed(timeout, run_many(io, repo, name, Many::Review(spec))).await
        }
        EffortCmd::Synthesize {
            effort,
            by,
            from,
            timeout,
        } => {
            let e = match efforts::get_effort(&repo, effort.as_deref()) {
                Ok(e) => e,
                Err(err) => return io.fail(err),
            };
            if !io.json {
                let _ = writeln!(
                    io.err,
                    "A synthesis for {}: from {}, by {}.",
                    scalar(e.get("name")),
                    from.as_deref().unwrap_or("the best attempt"),
                    by.as_deref().unwrap_or("its agent")
                );
            }
            let turn = Turn::Effort {
                repo,
                name: e["name"].as_str().map(String::from),
                agent: Some("synth".into()),
                kind: EffortTurn::Synthesize(json!({ "by": by, "from": from })),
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
                            scalar(e.get("round")),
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
                        &["Effort", "Status", "Agents", "Round", "Base", "PR", "Goal"],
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

/// The attempts of the effort's current round.
fn this_round(e: &Value) -> Vec<Value> {
    let n = e["round"].as_u64().unwrap_or(1);
    e["attempts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| a["round"].as_u64().unwrap_or(1) == n)
        .cloned()
        .collect()
}

enum Many {
    Implement,
    Continue(String),
    Round(Value),
    Review(Value),
}

/// Run several attempts at once: each one's steps on stderr as they come
/// (`› [agent] …`); then each answer, what it changed, and what's next.
async fn run_many(io: &mut Io<'_>, repo: String, name: Option<String>, what: Many) -> u8 {
    let json_mode = io.json;
    let color = io.color;
    let result = {
        let err = &mut *io.err;
        let on_event = |agent: &str, ev: AgentEvent| {
            if json_mode {
                return;
            }
            if let Some(l) = step_line(&ev) {
                let _ = writeln!(err, "{}", dim(&format!("› [{agent}] {l}"), color));
            }
        };
        match what {
            Many::Implement => efforts::implement(&repo, name.as_deref(), on_event).await,
            Many::Continue(p) => {
                efforts::continue_attempt(&repo, name.as_deref(), None, &p, on_event).await
            }
            Many::Round(spec) => efforts::next_round(&repo, name.as_deref(), &spec, on_event).await,
            Many::Review(spec) => {
                let r = efforts::cross_review(&repo, name.as_deref(), &spec, on_event).await;
                return review_done(io, r);
            }
        }
    };
    let e = match result {
        Ok(e) => e,
        Err(err) => return io.fail(err),
    };
    let now = this_round(&e);
    let any_done = now.iter().any(|a| a["status"] == "done");
    if json_mode {
        io.json_line(&e);
    } else {
        for a in &now {
            if a["by_hand"] == true {
                continue;
            }
            let agent = scalar(a.get("id"));
            let _ = writeln!(io.out, "── {agent} ──");
            let task = a["task"]
                .as_str()
                .and_then(|t| lexi_host::agents::get_task(t).ok());
            let last = task
                .as_ref()
                .and_then(|t| t["turns"].as_array().and_then(|x| x.last()).cloned())
                .unwrap_or(Value::Null);
            match (a["error"].as_str(), last["error"].as_str()) {
                (Some(e), _) | (None, Some(e)) => {
                    let _ = writeln!(io.out, "error: {e}");
                }
                _ => {
                    let _ = writeln!(io.out, "{}", last["text"].as_str().unwrap_or("").trim());
                }
            }
            let _ = writeln!(
                io.out,
                "[{} on {}: {} commit(s), {}]\n",
                scalar(a.get("status")),
                scalar(a.get("branch")),
                a["commits"].as_u64().unwrap_or(0),
                diffstat(a)
            );
        }
        let _ = writeln!(
            io.err,
            "{}",
            dim(
                &format!(
                    "effort {} · round {} · next: lexi effort check, review, judge, synthesize, pick ATTEMPT",
                    scalar(e.get("name")),
                    e["round"].as_u64().unwrap_or(1)
                ),
                color
            )
        );
    }
    if any_done {
        EXIT_OK
    } else {
        EXIT_FAILURE
    }
}

/// After `effort review`: each review, under who wrote it.
fn review_done(io: &mut Io<'_>, r: Result<Value, lexi_host::HostError>) -> u8 {
    let e = match r {
        Ok(e) => e,
        Err(err) => return io.fail(err),
    };
    let round = e["round"].as_u64().unwrap_or(1);
    let reviews: Vec<Value> = e["reviews"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|rv| rv["round"].as_u64() == Some(round))
        .cloned()
        .collect();
    let ok = reviews.iter().any(|rv| rv["status"] == "done");
    let mut human = String::new();
    for rv in &reviews {
        human.push_str(&format!(
            "── {} (attempt {}) reviews the others ──\n{}\n\n",
            scalar(rv.get("reviewer")),
            scalar(rv.get("letter")),
            match rv["status"].as_str() {
                Some("done") => scalar(rv.get("text")).trim().to_string(),
                _ => format!("error: {}", scalar(rv.get("error"))),
            }
        ));
    }
    human.push_str(&letters_line(&e));
    let code = io.result(human.trim_end().to_string(), e);
    if ok {
        code
    } else {
        EXIT_FAILURE
    }
}

/// `Letters: A = codex, B = claude-code`, for this round.
fn letters_line(e: &Value) -> String {
    let round = e["round"].as_u64().unwrap_or(1).to_string();
    let pairs: Vec<String> = e["letters"][&round]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(l, id)| format!("{l} = {}", scalar(Some(id))))
        .collect();
    if pairs.is_empty() {
        String::new()
    } else {
        format!("Letters: {}.", pairs.join(", "))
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

/// `passed in 12.3 s, merges cleanly` / `failed (exit 101) …`.
fn check_line(c: &Value) -> String {
    let mut s = match c["status"].as_str() {
        Some("pass") => "passed".to_string(),
        Some("fail") => format!("failed (exit {})", scalar(c.get("exit_code"))),
        _ => "couldn't run".to_string(),
    };
    if let Some(ms) = c["ms"].as_f64() {
        s.push_str(&format!(" in {:.1} s", ms / 1000.0));
    }
    match c["merges"].as_bool() {
        Some(true) => s.push_str(", merges cleanly"),
        Some(false) => s.push_str(", conflicts with the base"),
        None => {}
    }
    s
}

fn checks_text(r: &Value) -> String {
    let mut out = format!("Checked with `{}`:\n", scalar(r.get("command")));
    for c in r["checks"].as_array().into_iter().flatten() {
        out.push_str(&format!(
            "  {}: {}\n",
            scalar(c.get("attempt")),
            check_line(c)
        ));
        if c["status"] != "pass" {
            let t = scalar(c.get("tail"));
            let last: Vec<&str> = t.lines().rev().take(8).collect();
            for l in last.into_iter().rev() {
                out.push_str(&format!("      {l}\n"));
            }
            out.push_str(&format!("      (all of it: {})\n", scalar(c.get("log"))));
        }
    }
    out.trim_end().to_string()
}

fn judgement_text(j: &Value) -> String {
    if j["status"] != "done" {
        return format!("The judge couldn't rank them: {}", scalar(j.get("error")));
    }
    let mut out = format!(
        "The judge ({}) ranks round {}:\n",
        scalar(j.get("judge")),
        j["round"].as_u64().unwrap_or(1)
    );
    for (k, a) in j["ranking"].as_array().into_iter().flatten().enumerate() {
        let a = scalar(Some(a));
        out.push_str(&format!(
            "  {}. {a} — {}/10: {}\n",
            k + 1,
            scalar(j["scores"].get(&a)),
            scalar(j["reasons"].get(&a))
        ));
    }
    if let Some(b) = j["best"].as_str() {
        out.push_str(&format!("lexi effort pick {b} takes the judge's choice."));
    }
    out.trim_end().to_string()
}

/// An effort, for `effort show`.
fn effort_text(e: &Value) -> String {
    let mut out = format!(
        "{} · {} · {} · round {} · from {} ({})\nGoal: {}\n",
        scalar(e.get("name")),
        scalar(e.get("status")),
        e["shape"].as_str().unwrap_or("solo"),
        e["round"].as_u64().unwrap_or(1),
        scalar(e["base"].get("branch")),
        short(e["base"].get("commit")),
        scalar(e.get("goal")).trim()
    );
    let picked = e["result"]["branch"].as_str();
    for a in this_round(e) {
        let what = if a["by_hand"] == true {
            "yours (your branch)".to_string()
        } else if a["id"] == "synth" {
            format!(
                "synth (a synthesis by {}, from {})",
                scalar(a.get("agent")),
                scalar(a.get("from"))
            )
        } else {
            scalar(a.get("id"))
        };
        let mut line = format!(
            "Attempt: {what}{} on {}{}",
            a["model"]
                .as_str()
                .map(|m| format!(" ({m})"))
                .unwrap_or_default(),
            scalar(a.get("branch")),
            if picked == a["branch"].as_str() {
                " ★ picked"
            } else {
                ""
            }
        );
        if let Some(err) = a["error"].as_str() {
            line.push_str(&format!(" — couldn't start: {err}"));
        } else if a["by_hand"] == true {
            line.push_str(&format!(
                " — {} commit(s), {}",
                a["commits"].as_u64().unwrap_or(0),
                diffstat(&a)
            ));
        } else if a["task"].is_null() {
            line.push_str(" — not started (lexi effort implement)");
        } else {
            line.push_str(&format!(
                " — {} turn(s), {} commit(s), {}",
                a["turns"].as_u64().unwrap_or(0),
                a["commits"].as_u64().unwrap_or(0),
                diffstat(&a)
            ));
            if let Some(s) = a["status"].as_str() {
                line.push_str(&format!(", last turn {s}"));
            }
            if let Some(c) = a["cost_usd"].as_f64() {
                line.push_str(&format!(" · ~${c:.2}"));
            }
            if a["check"].is_object() {
                line.push_str(&format!(
                    "\n  check `{}`: {}",
                    scalar(a["check"].get("command")),
                    check_line(&a["check"])
                ));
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
    let round = e["round"].as_u64().unwrap_or(1);
    let reviewers: Vec<String> = e["reviews"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|rv| rv["round"].as_u64() == Some(round) && rv["status"] == "done")
        .map(|rv| {
            format!(
                "{} ({})",
                scalar(rv.get("reviewer")),
                scalar(rv.get("letter"))
            )
        })
        .collect();
    if !reviewers.is_empty() {
        out.push_str(&format!(
            "Reviews by {} (their text: --json, or lexi effort review again). {}\n",
            reviewers.join(", "),
            letters_line(e)
        ));
    }
    let j = &e["judgement"];
    if j["status"] == "done" && j["round"] == round {
        out.push_str(&judgement_text(j));
        out.push('\n');
    }
    for r in e["rounds"].as_array().into_iter().flatten() {
        out.push_str(&format!(
            "Round {}: {}{}\n",
            scalar(r.get("round")),
            scalar(r.get("prompt"))
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(70)
                .collect::<String>(),
            match r["comments"].as_u64() {
                Some(n) if n > 0 => format!(" ({n} review comment(s))"),
                _ => String::new(),
            }
        ));
    }
    for s in e["shipped"].as_array().into_iter().flatten() {
        out.push_str(&format!(
            "Shipped: {} to {}/{} ({}, {}){}\n",
            short(s.get("commit")),
            scalar(s.get("remote")),
            scalar(s.get("branch")),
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
