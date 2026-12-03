//! Coding agents (`docs/agent-abstraction.md`, step G2): configuring agents
//! (`agents.yaml`), and tasks — a prompt in a folder of the task's own
//! (files come back) or one of yours it reads — run by fake CLIs
//! (tests/fixtures/fake_claude.py, fake_codex.py, put in as the agents'
//! `command`). No real agent runs here.

mod common;

use std::path::{Path, PathBuf};

use common::{lexi, run, seeded_home, stderr, stdout};
use serde_json::{json, Value};

fn python() -> &'static str {
    if cfg!(windows) {
        "python"
    } else {
        "python3"
    }
}

fn fixture(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
        .to_string_lossy()
        .replace('\\', "/")
}

struct Env {
    home: tempfile::TempDir,
    ws: tempfile::TempDir,
    log: PathBuf,
}

/// A home whose claude-code and codex agents run the fakes; a folder of
/// yours with a README.
fn setup() -> Env {
    let home = seeded_home();
    let agents = format!(
        "agents:\n  claude-code:\n    command: ['{py}', '{c}']\n  codex:\n    command: ['{py}', '{x}']\n",
        py = python(),
        c = fixture("fake_claude.py"),
        x = fixture("fake_codex.py"),
    );
    std::fs::create_dir_all(home.path().join("agents")).unwrap();
    std::fs::write(home.path().join("agents/agents.yaml"), agents).unwrap();
    let ws = tempfile::tempdir().unwrap();
    std::fs::write(ws.path().join("README.md"), "# A project\n").unwrap();
    let log = home.path().join("agent-log.jsonl");
    Env { home, ws, log }
}

async fn lexi_run(env: &Env, args: &[&str]) -> std::process::Output {
    let mut cmd = lexi(env.home.path());
    cmd.args(args)
        .env("FAKE_AGENT_LOG", &env.log)
        // Lexi's own keys must not reach the agents (they'd bill them, §5).
        .env("ANTHROPIC_API_KEY", "sk-ant-lexi")
        .env("OPENAI_API_KEY", "sk-lexi")
        .env("CODEX_API_KEY", "sk-codex-lexi");
    run(cmd).await
}

/// `--json` output whatever the exit status.
async fn any(env: &Env, args: &[&str]) -> (bool, Value) {
    let mut a = vec!["--json"];
    a.extend_from_slice(args);
    let o = lexi_run(env, &a).await;
    let v = serde_json::from_str(stdout(&o).trim())
        .unwrap_or_else(|_| panic!("{args:?}: {}", stderr(&o)));
    (o.status.success(), v)
}

async fn ok(env: &Env, args: &[&str]) -> Value {
    let (good, v) = any(env, args).await;
    assert!(good, "{args:?}: {v}");
    v
}

async fn fails(env: &Env, args: &[&str]) -> String {
    let o = lexi_run(env, args).await;
    assert!(!o.status.success(), "{args:?} succeeded: {}", stdout(&o));
    stderr(&o)
}

fn calls(env: &Env) -> Vec<Value> {
    std::fs::read_to_string(&env.log)
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn same_dir(a: &str, b: &Path) -> bool {
    std::fs::canonicalize(a).ok() == std::fs::canonicalize(b).ok()
}

fn last_turn(task: &Value) -> &Value {
    task["turns"].as_array().unwrap().last().unwrap()
}

#[tokio::test]
async fn agents_are_configured_in_their_own_file() {
    let env = setup();
    let list = ok(&env, &["agents", "list"]).await;
    let names: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["claude-code", "codex"]);
    assert_eq!(list[0]["billing"], "signin");
    let drivers = ok(&env, &["agents", "drivers"]).await;
    assert_eq!(drivers[0]["kind"], "exec");
    assert_eq!(
        drivers[0]["keys"],
        json!({ "anthropic": "ANTHROPIC_API_KEY" })
    );
    assert_eq!(drivers[1]["keys"], json!({ "openai": "CODEX_API_KEY" }));

    // Changing a shipped agent writes only what differs.
    let a = ok(
        &env,
        &[
            "agents",
            "set",
            "claude-code",
            "--model",
            "opus",
            "--set",
            "effort=high",
            "--billing",
            "anthropic#work",
        ],
    )
    .await;
    assert_eq!(
        (&a["model"], &a["billing"], &a["settings"]),
        (
            &json!("opus"),
            &json!("anthropic#work"),
            &json!({ "effort": "high" })
        )
    );
    let file = std::fs::read_to_string(env.home.path().join("agents/agents.yaml")).unwrap();
    assert!(
        file.contains("model: opus") && file.contains("key: anthropic#work"),
        "{file}"
    );
    assert!(
        file.contains("fake_claude.py") && !file.contains("driver:"),
        "{file}"
    );
    ok(
        &env,
        &[
            "agents",
            "set",
            "claude-code",
            "--model",
            "none",
            "--unset",
            "effort",
            "--billing",
            "signin",
        ],
    )
    .await;
    let a = ok(&env, &["agents", "show", "claude-code"]).await;
    assert_eq!(
        (&a["model"], &a["billing"]),
        (&Value::Null, &json!("signin"))
    );

    // What's checked.
    assert!(
        fails(&env, &["agents", "set", "claude-code", "--set", "nope=1"])
            .await
            .contains("has no setting \"nope\"")
    );
    assert!(fails(
        &env,
        &["agents", "set", "claude-code", "--set", "effort=ultra"]
    )
    .await
    .contains("one of"));
    let e = fails(
        &env,
        &["agents", "set", "claude-code", "--billing", "openai#work"],
    )
    .await;
    assert!(e.contains("anthropic#KEY"), "{e}");
    assert!(fails(&env, &["agents", "set", "nobody", "--model", "x"])
        .await
        .contains("no agent \"nobody\""));

    // Agents of your own, on a driver.
    let a = ok(
        &env,
        &[
            "agents",
            "add",
            "claude-opus",
            "--driver",
            "claude-code",
            "--model",
            "opus",
        ],
    )
    .await;
    assert_eq!(
        (&a["driver"], &a["model"]),
        (&json!("claude-code"), &json!("opus"))
    );
    assert!(
        fails(&env, &["agents", "add", "claude-opus", "--driver", "codex"])
            .await
            .contains("already")
    );
    assert!(fails(&env, &["agents", "add", "x", "--driver", "nope"])
        .await
        .contains("no agent driver \"nope\""));
    assert_eq!(
        ok(&env, &["agents", "rm", "claude-opus"]).await["removed"],
        true
    );
    // A shipped one goes back to its defaults (here: the real `claude`).
    assert_eq!(ok(&env, &["agents", "rm", "codex"]).await["reset"], true);
    assert!(fails(&env, &["agents", "rm", "codex"])
        .await
        .contains("nothing to remove"));
}

#[tokio::test]
async fn a_task_in_its_own_folder_returns_its_files_and_continues() {
    let env = setup();
    let o = lexi_run(
        &env,
        &[
            "agents",
            "run",
            "claude-code",
            "Draw it\nWRITE chart.svg <svg/>\nWRITE notes.txt tall",
        ],
    )
    .await;
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(stderr(&o).contains("› Write chart.svg"), "{}", stderr(&o));
    assert!(
        stdout(&o).contains("Answer: WRITE notes.txt tall"),
        "{}",
        stdout(&o)
    );
    assert!(stdout(&o).contains("[saved image: "), "{}", stdout(&o));
    assert!(
        stderr(&o).contains("turn 1") && stderr(&o).contains("its sign-in"),
        "{}",
        stderr(&o)
    );

    let task = ok(&env, &["agents", "tasks", "show"]).await;
    assert_eq!(task["folder"]["kind"], "own");
    let own = PathBuf::from(task["folder"]["path"].as_str().unwrap());
    let t = last_turn(&task);
    assert_eq!(t["status"], "done", "{t}");
    let files = t["files"].as_array().unwrap();
    assert_eq!(files.len(), 2, "{t}");
    assert_eq!(
        (&files[0]["type"], &files[0]["media_type"]),
        (&json!("image"), &json!("image/svg+xml"))
    );
    assert_eq!(
        (&files[1]["type"], &files[1]["name"]),
        (&json!("file"), &json!("notes.txt"))
    );
    assert!(files[0]["path"].as_str().unwrap().ends_with("t1-chart.svg"));
    assert_eq!(t["thread"], "sess-1");
    // Run in its folder with leave to write there, told so, without Lexi's key.
    let c = &calls(&env)[0];
    assert!(c["argv"].to_string().contains("acceptEdits"), "{c}");
    assert!(same_dir(c["cwd"].as_str().unwrap(), &own), "{c}");
    assert!(c["stdin"]
        .as_str()
        .unwrap()
        .starts_with("[Your current folder is empty"));
    assert_eq!(c["anthropic_key"], false, "{c}");

    // The next turn resumes its conversation; only what changed comes back.
    let task = ok(
        &env,
        &[
            "agents",
            "tasks",
            "continue",
            "Again\nWRITE chart.svg <svg/> v2",
        ],
    )
    .await;
    let t = last_turn(&task);
    assert_eq!(t["n"], 2);
    let files = t["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{t}");
    assert!(files[0]["path"].as_str().unwrap().ends_with("t2-chart.svg"));
    assert_eq!(t["cost_usd"], 0.15, "{t}");
    let c = &calls(&env)[1];
    assert!(
        c["argv"].to_string().contains("\"--resume\",\"sess-1\""),
        "{c}"
    );
    assert!(
        !c["stdin"].as_str().unwrap().contains("folder is empty"),
        "{c}"
    );

    // Codex in its own folder: a sandbox it may write in.
    let task = ok(&env, &["agents", "run", "codex", "WRITE out.txt hi"]).await;
    assert_eq!(last_turn(&task)["files"][0]["name"], "out.txt");
    let c = calls(&env)
        .into_iter()
        .find(|x| x["agent"] == "codex")
        .unwrap();
    assert!(c["argv"].to_string().contains("workspace-write"), "{c}");
    assert_eq!(c["keys"], json!([]), "{c}");

    let list = ok(&env, &["agents", "tasks", "list"]).await;
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert_eq!(list[0]["agent"], "codex");
    assert_eq!(list[1]["turns"], 2);
}

#[tokio::test]
async fn a_task_reads_a_folder_of_yours() {
    let env = setup();
    let ws = env.ws.path().to_string_lossy().to_string();
    let task = ok(
        &env,
        &["agents", "run", "claude-code", "Why?", "--folder", &ws],
    )
    .await;
    assert_eq!(task["folder"]["kind"], "read");
    let t = last_turn(&task);
    assert_eq!(t["status"], "done");
    assert!(t.get("files").is_none(), "{t}");
    let c = &calls(&env)[0];
    assert!(
        c["argv"]
            .to_string()
            .contains("\"--permission-mode\",\"plan\""),
        "{c}"
    );
    assert!(same_dir(c["cwd"].as_str().unwrap(), env.ws.path()), "{c}");
    assert_eq!(c["stdin"], "Why?");
    let e = fails(
        &env,
        &[
            "agents",
            "run",
            "claude-code",
            "Why?",
            "--folder",
            "/no/such/folder",
        ],
    )
    .await;
    assert!(e.contains("isn't a folder"), "{e}");
}

#[tokio::test]
async fn an_agent_bills_a_provider_key_when_told_to() {
    let env = setup();
    for (p, v) in [("anthropic#work", "sk-ant-work"), ("openai#ci", "sk-ci")] {
        ok(&env, &["providers", "api-key", "set", p, "-v", v]).await;
    }
    ok(
        &env,
        &[
            "agents",
            "set",
            "claude-code",
            "--billing",
            "anthropic#work",
        ],
    )
    .await;
    let o = lexi_run(&env, &["agents", "run", "claude-code", "Hi"]).await;
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("billed to anthropic#work"),
        "{}",
        stderr(&o)
    );
    assert_eq!(calls(&env)[0]["anthropic_key_value"], "sk-ant-work");

    // One task can bill another key.
    let task = ok(
        &env,
        &["agents", "run", "codex", "Hi", "--key", "openai#ci"],
    )
    .await;
    assert_eq!(last_turn(&task)["billing"], "openai#ci");
    let c = calls(&env)
        .into_iter()
        .find(|x| x["agent"] == "codex")
        .unwrap();
    assert_eq!(
        (&c["codex_key_value"], &c["keys"]),
        (&json!("sk-ci"), &json!(["CODEX_API_KEY"]))
    );
    // Keys aren't kept anywhere in the task.
    let saved = std::fs::read_to_string(
        env.home
            .path()
            .join("agents/tasks")
            .join(task["id"].as_str().unwrap())
            .join("task.json"),
    )
    .unwrap();
    assert!(
        !saved.contains("sk-ci") && !saved.contains("sk-ant"),
        "{saved}"
    );

    // A key the agent can't take, or one that isn't there.
    let e = fails(
        &env,
        &["agents", "run", "codex", "Hi", "--key", "anthropic#work"],
    )
    .await;
    assert!(e.contains("openai#KEY"), "{e}");
    let (good, task) = any(
        &env,
        &[
            "agents",
            "run",
            "claude-code",
            "Hi",
            "--key",
            "anthropic#nope",
        ],
    )
    .await;
    assert!(!good);
    let t = last_turn(&task);
    assert_eq!(t["status"], "error");
    assert!(t["error"].as_str().unwrap().contains("nope"), "{t}");
}

#[tokio::test]
async fn failures_are_kept_and_explained() {
    let env = setup();
    for (msg, want) in [
        ("CRASH now", "boom: not signed in"),
        ("FAIL now", "Reached the maximum number of turns"),
    ] {
        let (good, task) = any(&env, &["agents", "run", "claude-code", msg]).await;
        assert!(!good);
        let t = last_turn(&task);
        assert_eq!(t["status"], "error", "{t}");
        assert!(t["error"].as_str().unwrap().contains(want), "{t}");
    }
    ok(
        &env,
        &[
            "agents",
            "set",
            "codex",
            "--command",
            "no-such-agent-cli exec",
        ],
    )
    .await;
    let (_, task) = any(&env, &["agents", "run", "codex", "Hi"]).await;
    assert!(
        last_turn(&task)["error"]
            .as_str()
            .unwrap()
            .contains("isn't installed"),
        "{task}"
    );
    // Both are kept.
    assert_eq!(
        ok(&env, &["agents", "tasks", "list"])
            .await
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[tokio::test]
async fn tasks_are_kept_up_to_a_limit_and_can_be_deleted() {
    let env = setup();
    let e = fails(&env, &["config", "set", "agents_parallel", "0"]).await;
    assert!(e.contains("from 1"), "{e}");
    ok(&env, &["config", "set", "agent_tasks_keep", "2"]).await;
    let mut ids = Vec::new();
    for i in 0..3 {
        let t = ok(
            &env,
            &["agents", "run", "claude-code", &format!("Task {i}")],
        )
        .await;
        ids.push(t["id"].as_str().unwrap().to_string());
    }
    let list = ok(&env, &["agents", "tasks", "list"]).await;
    let kept: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(kept, [ids[2].as_str(), ids[1].as_str()]);
    let r = ok(&env, &["agents", "tasks", "rm", &ids[1], "--dry-run"]).await;
    assert_eq!(
        (&r["removed"], &r["dry_run"]),
        (&json!([ids[1]]), &json!(true))
    );
    ok(&env, &["agents", "tasks", "rm", &ids[1]]).await;
    assert_eq!(
        ok(&env, &["agents", "tasks", "list"])
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(fails(&env, &["agents", "tasks", "show", &ids[0]])
        .await
        .contains("no task"));
}
