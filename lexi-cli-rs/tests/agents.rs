//! Coding agents (`docs/agent-abstraction.md`, step G2): configuring agents
//! (`agents.yaml`), and tasks — a prompt in a folder of the task's own
//! (files come back) or one of yours it reads — run by fake CLIs
//! (tests/fixtures/fake_claude.py, fake_codex.py, put in as the agents'
//! `command`). No real agent runs here.

mod common;

use std::path::{Path, PathBuf};

use common::{lexi, run, seeded_home, stderr, stdout};
use serde_json::{json, Value};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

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
        "agents:\n  claude-code:\n    command: ['{py}', '{c}']\n  codex:\n    command: ['{py}', '{x}']\n  claude-code-acp:\n    command: ['{py}', '{a}']\n",
        py = python(),
        c = fixture("fake_claude.py"),
        x = fixture("fake_codex.py"),
        a = fixture("fake_acp.py"),
    );
    std::fs::create_dir_all(home.path().join("agents")).unwrap();
    std::fs::write(home.path().join("agents/agents.yaml"), agents).unwrap();
    let ws = tempfile::tempdir().unwrap();
    std::fs::write(ws.path().join("README.md"), "# A project\n").unwrap();
    let log = home.path().join("agent-log.jsonl");
    Env { home, ws, log }
}

async fn lexi_run(env: &Env, args: &[&str]) -> std::process::Output {
    lexi_run_with(env, args, &[]).await
}

/// [`lexi_run`] with more environment variables (the fake ACP agent's).
async fn lexi_run_with(env: &Env, args: &[&str], vars: &[(&str, &str)]) -> std::process::Output {
    let mut cmd = lexi(env.home.path());
    for (k, v) in vars {
        cmd.env(k, v);
    }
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
    assert_eq!(
        names,
        [
            "claude-code",
            "codex",
            "claude-code-acp",
            "codex-acp",
            "gemini",
            "agy"
        ]
    );
    assert_eq!(list[0]["billing"], "signin");
    let drivers = ok(&env, &["agents", "drivers"]).await;
    assert_eq!(drivers[0]["kind"], "exec");
    assert_eq!(
        drivers[0]["keys"],
        json!({ "anthropic": "ANTHROPIC_API_KEY" })
    );
    assert_eq!(drivers[1]["keys"], json!({ "openai": "CODEX_API_KEY" }));
    assert_eq!(
        (&drivers[2]["name"], &drivers[2]["kind"]),
        (&json!("claude-code-acp"), &json!("acp"))
    );
    // An ACP agent whose command isn't there isn't installed (it isn't run:
    // it would wait for messages).
    let agy = list
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "agy")
        .unwrap();
    if std::process::Command::new("agy")
        .arg("--version")
        .output()
        .is_err()
    {
        assert_eq!(agy["installed"], false, "{agy}");
    }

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
    // A folder of yours: only once agents may work there.
    let e = fails(
        &env,
        &["agents", "run", "claude-code", "Why?", "--folder", &ws],
    )
    .await;
    assert!(e.contains("pass --yes, or run lexi agents trust"), "{e}");
    assert!(calls(&env).is_empty());
    let task = ok(
        &env,
        &[
            "agents",
            "run",
            "claude-code",
            "Why?",
            "--folder",
            &ws,
            "--yes",
        ],
    )
    .await;
    assert_eq!(task["folder"]["kind"], "read");
    // Remembered, for the folders in it too.
    let trusted = ok(&env, &["agents", "trusted"]).await;
    assert_eq!(trusted.as_array().unwrap().len(), 1, "{trusted}");
    std::fs::create_dir(env.ws.path().join("sub")).unwrap();
    let sub = env.ws.path().join("sub").to_string_lossy().to_string();
    ok(
        &env,
        &["agents", "run", "claude-code", "Why?", "--folder", &sub],
    )
    .await;
    ok(&env, &["agents", "untrust", &ws]).await;
    fails(
        &env,
        &["agents", "run", "claude-code", "Why?", "--folder", &sub],
    )
    .await;
    ok(&env, &["agents", "trust", &ws]).await;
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

// --- ACP (G3): the fake ACP agent as claude-code-acp's command ----------------

/// `--json` output of a run with the fake ACP agent's variables.
async fn acp_run(env: &Env, args: &[&str], vars: &[(&str, &str)]) -> (bool, Value) {
    let mut a = vec!["--json"];
    a.extend_from_slice(args);
    let o = lexi_run_with(env, &a, vars).await;
    let v = serde_json::from_str(stdout(&o).trim())
        .unwrap_or_else(|_| panic!("{args:?}: {}", stderr(&o)));
    (o.status.success(), v)
}

fn acp_calls(env: &Env) -> Vec<Value> {
    calls(env)
        .into_iter()
        .filter(|c| c["agent"] == "acp")
        .collect()
}

#[tokio::test]
async fn an_acp_agent_works_in_its_own_folder_and_lexi_answers_its_permissions() {
    let env = setup();
    let o = lexi_run(
        &env,
        &[
            "agents",
            "run",
            "claude-code-acp",
            "Draw it\nWRITE chart.svg <svg/>\nOUTSIDE\nRUN python plot.py",
        ],
    )
    .await;
    assert!(o.status.success(), "{}", stderr(&o));
    let err = stderr(&o);
    assert!(err.contains("› Read README.md"), "{err}");
    assert!(err.contains("› Write chart.svg"), "{err}");
    assert!(
        err.contains("Refused: Run python plot.py (only a task in a copy runs commands (--copy))"),
        "{err}"
    );
    assert!(
        err.contains("Refused: Write elsewhere.txt (outside the task's folder: "),
        "{err}"
    );
    assert!(
        stdout(&o).starts_with(
            "Let me look.
Answer: RUN python plot.py
"
        ),
        "{}",
        stdout(&o)
    );

    let task = ok(&env, &["agents", "tasks", "show"]).await;
    let t = last_turn(&task);
    assert_eq!(t["status"], "done", "{t}");
    assert_eq!(t["text"], "Answer: RUN python plot.py");
    assert_eq!(t["thread"], "acp-1");
    assert_eq!(t["cost_usd"], 0.05);
    assert_eq!(t["files"][0]["name"], "chart.svg", "{t}");
    let own = PathBuf::from(task["folder"]["path"].as_str().unwrap());
    assert_eq!(
        std::fs::read_to_string(own.join("chart.svg"))
            .unwrap()
            .replace('\r', ""),
        "<svg/> (acp)\n"
    );
    let denied: Vec<&str> = t["denied"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["kind"].as_str().unwrap())
        .collect();
    assert_eq!(denied, ["edit", "execute"], "{t}");

    let c = &acp_calls(&env)[0];
    assert_eq!(
        c["methods"],
        json!([
            "initialize",
            "session/new",
            "session/set_mode",
            "session/prompt"
        ]),
        "{c}"
    );
    assert_eq!(c["modes"], json!(["acceptEdits"]));
    assert_eq!(
        c["client_caps"]["fs"],
        json!({ "readTextFile": true, "writeTextFile": true })
    );
    assert_eq!(c["client_caps"]["terminal"], false);
    assert_eq!(
        c["permissions"],
        json!([
            { "kind": "edit", "outcome": "allow" },
            { "kind": "edit", "outcome": "reject" },
            { "kind": "execute", "outcome": "reject" },
        ])
    );
    assert_eq!(c["fs"], json!([{ "write": "chart.svg", "ok": true }]));
    assert!(c["prompt"]
        .as_str()
        .unwrap()
        .starts_with("[Your current folder is empty"));
    assert_eq!(
        c["anthropic_key_value"],
        Value::Null,
        "Lexi's key never reaches it"
    );

    // The next turn loads its session: the replayed history isn't shown.
    let o = lexi_run(&env, &["agents", "tasks", "continue", "Again"]).await;
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(!stdout(&o).contains("earlier answer"), "{}", stdout(&o));
    let task = ok(&env, &["agents", "tasks", "show"]).await;
    let t = last_turn(&task);
    assert_eq!(
        (&t["text"], &t["cost_usd"]),
        (&json!("Answer: Again"), &json!(0.07)),
        "{t}"
    );
    let c = &acp_calls(&env)[1];
    assert_eq!(c["resumed"], "acp-1");
    assert_eq!(c["methods"][1], "session/load");
    assert_eq!(c["prompt"], "Again");
}

#[tokio::test]
async fn an_acp_agent_only_reads_a_folder_of_yours() {
    let env = setup();
    let ws = env.ws.path().to_string_lossy().to_string();
    let task = ok(
        &env,
        &[
            "agents",
            "run",
            "claude-code-acp",
            "Look\nWRITE x.txt hi\nFSWRITE y.txt hi\nREADFS README.md",
            "--folder",
            &ws,
            "--yes",
        ],
    )
    .await;
    let t = last_turn(&task);
    assert_eq!(t["status"], "done", "{t}");
    assert_eq!(t["text"], "Answer: READFS README.md (read: # A project)");
    assert!(!env.ws.path().join("x.txt").exists() && !env.ws.path().join("y.txt").exists());
    let c = &acp_calls(&env)[0];
    assert_eq!(c["modes"], json!(["plan"]));
    assert_eq!(c["client_caps"]["fs"]["writeTextFile"], false);
    assert_eq!(
        c["permissions"],
        json!([{ "kind": "edit", "outcome": "reject" }])
    );
    assert_eq!(
        c["fs"],
        json!([{ "write": "y.txt", "ok": false }, { "read": "README.md", "ok": true }])
    );
    assert_eq!(t["denied"].as_array().unwrap().len(), 2, "{t}");
}

#[tokio::test]
async fn acp_models_resuming_and_failures() {
    let env = setup();
    // The model is a config option; one it doesn't offer is a warning.
    let (good, task) = acp_run(
        &env,
        &["agents", "run", "claude-code-acp", "Hi", "--model", "opus"],
        &[],
    )
    .await;
    assert!(good, "{task}");
    assert_eq!(acp_calls(&env)[0]["options"], json!([{ "model": "opus" }]));
    let (good, task) = acp_run(
        &env,
        &["agents", "run", "claude-code-acp", "Hi", "--model", "nope"],
        &[],
    )
    .await;
    assert!(good);
    assert!(
        last_turn(&task)["warnings"][0]
            .as_str()
            .unwrap()
            .contains("didn't take the model nope"),
        "{task}"
    );

    // An agent that resumes doesn't replay.
    let caps = [("FAKE_ACP_CAPS", "resume")];
    acp_run(&env, &["agents", "run", "claude-code-acp", "One"], &caps).await;
    let (good, _) = acp_run(&env, &["agents", "tasks", "continue", "Two"], &caps).await;
    assert!(good);
    let c = acp_calls(&env).pop().unwrap();
    assert_eq!(c["methods"][1], "session/resume", "{c}");
    // One that can do neither starts afresh, and says so.
    let none = [("FAKE_ACP_CAPS", "none")];
    acp_run(&env, &["agents", "run", "claude-code-acp", "One"], &none).await;
    let (_, task) = acp_run(&env, &["agents", "tasks", "continue", "Two"], &none).await;
    assert!(
        last_turn(&task)["warnings"][0]
            .as_str()
            .unwrap()
            .contains("can't go on with its conversation"),
        "{task}"
    );

    for (vars, prompt, want) in [
        (
            vec![("FAKE_ACP_AUTH", "1")],
            "Hi",
            "needs signing in: run `claude auth login`",
        ),
        (vec![], "REFUSE this", "refused"),
        (vec![], "CRASH now", "boom: the adapter crashed"),
    ] {
        let (good, task) =
            acp_run(&env, &["agents", "run", "claude-code-acp", prompt], &vars).await;
        assert!(!good, "{prompt}");
        let t = last_turn(&task);
        assert_eq!(t["status"], "error", "{t}");
        assert!(t["error"].as_str().unwrap().contains(want), "{t}");
    }
}

// --- Copies (G4): a git worktree of your folder, diffs, Apply ----------------

fn git(dir: &Path, args: &[&str]) -> String {
    let o = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .expect("git");
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).to_string()
}

/// Your folder as a git repository with one commit (its README).
fn git_repo(ws: &Path) {
    git(ws, &["init", "-q"]);
    git(ws, &["config", "core.autocrlf", "false"]);
    git(ws, &["add", "-A"]);
    git(ws, &["commit", "-q", "-m", "start"]);
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap().replace('\r', "")
}

#[tokio::test]
async fn a_task_in_a_copy_changes_the_copy_and_apply_brings_it_over() {
    let env = setup();
    let ws_dir = env.ws.path().to_path_buf();
    let ws = ws_dir.to_string_lossy().to_string();
    // A copy needs a repository.
    let e = fails(
        &env,
        &[
            "agents",
            "run",
            "claude-code",
            "Fix",
            "--folder",
            &ws,
            "--copy",
            "--yes",
        ],
    )
    .await;
    assert!(e.contains("isn't in a git repository"), "{e}");
    git_repo(&ws_dir);

    let o = lexi_run(
        &env,
        &[
            "agents",
            "run",
            "claude-code",
            "Fix it\nWRITE notes.txt hello",
            "--folder",
            &ws,
            "--copy",
            "--yes",
        ],
    )
    .await;
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        stdout(&o).contains("[changed 1 file, +1 −0 in its copy"),
        "{}",
        stdout(&o)
    );
    let task = ok(&env, &["agents", "tasks", "show"]).await;
    let id = task["id"].as_str().unwrap().to_string();
    assert_eq!(task["folder"]["kind"], "copy");
    let t = last_turn(&task);
    assert_eq!(t["diff"]["paths"], json!(["notes.txt"]), "{t}");
    assert!(read(Path::new(t["diff"]["path"].as_str().unwrap())).contains("+hello (claude)"));
    assert!(
        !ws_dir.join("notes.txt").exists(),
        "your folder is untouched"
    );
    let c = &calls(&env)[0];
    assert!(c["argv"].to_string().contains("acceptEdits"), "{c}");
    let wt = PathBuf::from(task["folder"]["worktree"].as_str().unwrap());
    assert!(same_dir(c["cwd"].as_str().unwrap(), &wt), "{c}");

    // Its changes, file by file.
    let d = ok(&env, &["agents", "tasks", "diff"]).await;
    let f = &d["files"][0];
    assert_eq!(
        (&f["path"], &f["status"]),
        (&json!("notes.txt"), &json!("added")),
        "{d}"
    );
    assert!(
        f["patch"].as_str().unwrap().contains("+hello (claude)"),
        "{d}"
    );
    assert!(fails(&env, &["agents", "tasks", "diff", "--turn", "9"])
        .await
        .contains("no turn 9"));

    // Apply: a dry run changes nothing; then it's in your folder, uncommitted.
    let r = ok(&env, &["agents", "tasks", "apply", "--dry-run"]).await;
    assert_eq!(r["applied"], false);
    assert!(!ws_dir.join("notes.txt").exists());
    let r = ok(&env, &["agents", "tasks", "apply"]).await;
    assert_eq!(
        (&r["applied"], &r["turn"]),
        (&json!(true), &json!(1)),
        "{r}"
    );
    assert_eq!(read(&ws_dir.join("notes.txt")), "hello (claude)\n");
    assert!(git(&ws_dir, &["status", "--porcelain"]).contains("notes.txt"));
    assert!(fails(&env, &["agents", "tasks", "apply"])
        .await
        .contains("already in your folder"));
    // A later turn applies only what's new.
    ok(
        &env,
        &["agents", "tasks", "continue", "More\nWRITE more.txt again"],
    )
    .await;
    let r = ok(&env, &["agents", "tasks", "apply", &id]).await;
    assert_eq!(r["paths"], json!(["more.txt"]), "{r}");

    // Deleting the task removes its worktree and branch.
    ok(&env, &["agents", "tasks", "rm", &id]).await;
    assert!(!wt.exists());
    assert!(git(&ws_dir, &["branch", "--list", "lexi/*"])
        .trim()
        .is_empty());
}

#[tokio::test]
async fn an_acp_agent_may_run_commands_in_a_copy() {
    let env = setup();
    git_repo(env.ws.path());
    let ws = env.ws.path().to_string_lossy().to_string();
    let task = ok(
        &env,
        &[
            "agents",
            "run",
            "claude-code-acp",
            "Fix\nRUN cargo test\nRUN git push origin HEAD\nWRITE a.txt x",
            "--folder",
            &ws,
            "--copy",
            "--yes",
        ],
    )
    .await;
    let t = last_turn(&task);
    assert_eq!(t["status"], "done", "{t}");
    assert_eq!(t["diff"]["paths"], json!(["a.txt"]), "{t}");
    let c = &acp_calls(&env)[0];
    // Commands run in a copy, but not ones that publish: only Lexi pushes.
    assert_eq!(
        c["permissions"],
        json!([
            { "kind": "execute", "outcome": "allow" },
            { "kind": "execute", "outcome": "reject" },
            { "kind": "edit", "outcome": "allow" }
        ])
    );
    assert!(
        t["timeline"].to_string().contains("only Lexi pushes"),
        "{}",
        t["timeline"]
    );
    assert_eq!(c["modes"], json!(["acceptEdits"]));
}

/// An Anthropic-style stream that writes `text`.
fn messages_sse(text: &str) -> ResponseTemplate {
    let ev = |name: &str, data: Value| format!("event: {name}\ndata: {data}\n\n");
    let body = [
        ev("message_start", json!({ "type": "message_start", "message": { "model": "j-model", "usage": { "input_tokens": 5 } } })),
        ev("content_block_delta", json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": text } })),
        ev("message_delta", json!({ "type": "message_delta", "delta": { "stop_reason": "end_turn" }, "usage": { "output_tokens": 2 } })),
        ev("message_stop", json!({ "type": "message_stop" })),
    ]
    .concat();
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/event-stream")
        .set_body_string(body)
}

#[tokio::test]
async fn several_agents_take_the_same_task_and_a_model_judges_them() {
    let env = setup();
    git_repo(env.ws.path());
    let ws = env.ws.path().to_string_lossy().to_string();
    let server = MockServer::start().await;
    let verdict = r#"{"ranking": ["A", "B"], "best": "A", "reasons": {"A": "right", "B": "thin"}, "scores": {"A": 9, "B": 5}}"#;
    Mock::given(method("POST"))
        .and(path("/j/messages"))
        .respond_with(messages_sse(verdict))
        .mount(&server)
        .await;
    std::fs::write(
        env.home.path().join("providers/providers-config.yaml"),
        format!(
            "providers:\n  j:\n    url: {}/j\n    api: messages\n    api_key: k\n    default_model: j-model\n",
            server.uri()
        ),
    )
    .unwrap();

    let o = lexi_run(
        &env,
        &[
            "agents",
            "compare",
            "claude-code,codex",
            "Fix it\nWRITE notes.txt hello",
            "--folder",
            &ws,
            "--copy",
            "--yes",
            "--judge",
            "j",
        ],
    )
    .await;
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("› [claude-code] Write notes.txt"),
        "{}",
        stderr(&o)
    );
    assert!(stderr(&o).contains("› [codex] Ran"), "{}", stderr(&o));
    let out = stdout(&o);
    assert!(
        out.contains("── claude-code ·") && out.contains("── codex ·"),
        "{out}"
    );
    assert!(out.contains("Judged by j"), "{out}");

    let c = ok(&env, &["agents", "comparisons", "show"]).await;
    let tasks = c["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 2);
    assert!(tasks.iter().all(|t| t["status"] == "done"), "{c}");
    let j = &c["judgement"];
    assert_eq!(j["status"], "done", "{j}");
    let best_agent = j["agents"][j["best"].as_str().unwrap()].as_str().unwrap();
    assert!(["claude-code", "codex"].contains(&best_agent), "{j}");
    assert_eq!(j["ranking"].as_array().unwrap().len(), 2);
    // Each in its own copy; the judge read both diffs, blind.
    let bodies: Vec<Value> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect();
    let input = bodies[0]["messages"][0]["content"].to_string();
    assert!(
        input.contains("<task>")
            && input.contains("+hello (claude)")
            && input.contains("+hello (codex)"),
        "{input}"
    );
    assert!(
        !input.contains("claude-code") && !input.contains("\"codex\""),
        "the judge doesn't see names: {input}"
    );

    // Judged again, and listed; deleting it deletes its tasks.
    let j2 = ok(&env, &["agents", "judge"]).await;
    assert_eq!(j2["status"], "done");
    let list = ok(&env, &["agents", "comparisons", "list"]).await;
    // (Labels are shuffled again, so the best may change: it's the latest.)
    let best_now = j2["agents"][j2["best"].as_str().unwrap()].clone();
    assert_eq!(list[0]["best"], best_now);
    let id = c["id"].as_str().unwrap();
    let r = ok(&env, &["agents", "comparisons", "rm", id]).await;
    assert_eq!(r["tasks"].as_array().unwrap().len(), 2);
    assert_eq!(ok(&env, &["agents", "tasks", "list"]).await, json!([]));
    assert!(git(env.ws.path(), &["branch", "--list", "lexi/*"])
        .trim()
        .is_empty());

    assert!(fails(&env, &["agents", "compare", "claude-code", "Hi"])
        .await
        .contains("two agents or more"));
}
