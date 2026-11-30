//! Coding agents as session participants (`docs/agent-design.md`, step A1):
//! a fake `claude` (tests/fixtures/fake_claude.py, run through the
//! provider's `command`) answers in the session's workspace, resumes its own
//! session, reports its steps, gets the answer the conversation continued
//! from, and is judged with its steps. No real agent runs here.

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

fn fake_agent() -> String {
    fixture("fake_claude.py")
}

/// An Anthropic-style stream that writes `text`.
fn messages_sse(text: &str) -> ResponseTemplate {
    let ev = |name: &str, data: Value| format!("event: {name}\ndata: {data}\n\n");
    let body = [
        ev("message_start", json!({ "type": "message_start", "message": { "model": "m", "usage": { "input_tokens": 5 } } })),
        ev("content_block_delta", json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": text } })),
        ev("message_delta", json!({ "type": "message_delta", "delta": { "stop_reason": "end_turn" }, "usage": { "output_tokens": 2 } })),
        ev("message_stop", json!({ "type": "message_stop" })),
    ]
    .concat();
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/event-stream")
        .set_body_string(body)
}

struct Env {
    server: MockServer,
    home: tempfile::TempDir,
    ws: tempfile::TempDir,
    log: PathBuf,
}

/// `m` answers (Messages API), `j` judges (best: A), `claude-code` is the
/// fake agent; the workspace has a README.
async fn setup() -> Env {
    let server = MockServer::start().await;
    let verdict = r#"{"ranking": ["A", "B"], "best": "A", "reasons": {"A": "right", "B": "thin"}, "scores": {"A": 9, "B": 5}}"#;
    for (p, text) in [("/m/messages", "from m"), ("/j/messages", verdict)] {
        Mock::given(method("POST"))
            .and(path(p))
            .respond_with(messages_sse(text))
            .mount(&server)
            .await;
    }
    let home = seeded_home();
    let url = server.uri();
    let mut cfg = String::from("providers:\n");
    for name in ["m", "j"] {
        cfg.push_str(&format!(
            "  {name}:\n    url: {url}/{name}\n    api: messages\n    api_key: k\n    default_model: {name}-model\n"
        ));
    }
    cfg.push_str(&format!(
        "  claude-code:\n    template: claude-code\n    command: ['{}', '{}']\n",
        python(),
        fake_agent()
    ));
    cfg.push_str(&format!(
        "  codex:\n    template: codex\n    command: ['{}', '{}']\n",
        python(),
        fixture("fake_codex.py")
    ));
    std::fs::write(home.path().join("providers/providers-config.yaml"), cfg).unwrap();
    let ws = tempfile::tempdir().unwrap();
    std::fs::write(ws.path().join("README.md"), "# A project\n").unwrap();
    let log = home.path().join("agent-log.jsonl");
    Env {
        server,
        home,
        ws,
        log,
    }
}

async fn lexi_run(env: &Env, args: &[&str]) -> std::process::Output {
    let mut cmd = lexi(env.home.path());
    cmd.args(args)
        .env("FAKE_AGENT_LOG", &env.log)
        // Lexi's own keys must not reach the agents (they'd bill them, §6).
        .env("ANTHROPIC_API_KEY", "sk-ant-lexi")
        .env("OPENAI_API_KEY", "sk-lexi")
        .env("CODEX_API_KEY", "sk-codex-lexi");
    run(cmd).await
}

/// `--json` output whatever the exit status (a turn whose every reply
/// failed exits 1).
async fn any(env: &Env, args: &[&str]) -> Value {
    let mut a = vec!["--json"];
    a.extend_from_slice(args);
    let o = lexi_run(env, &a).await;
    serde_json::from_str(stdout(&o).trim()).unwrap_or_else(|_| panic!("{args:?}: {}", stderr(&o)))
}

async fn ok(env: &Env, args: &[&str]) -> Value {
    let mut a = vec!["--json"];
    a.extend_from_slice(args);
    let o = lexi_run(env, &a).await;
    assert!(o.status.success(), "{args:?}: {}", stderr(&o));
    serde_json::from_str(stdout(&o).trim()).unwrap()
}

fn calls(env: &Env) -> Vec<Value> {
    std::fs::read_to_string(&env.log)
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn reply<'a>(turn: &'a Value, pid: &str) -> &'a Value {
    turn["replies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["participant"] == pid)
        .unwrap()
}

#[tokio::test]
async fn an_agent_answers_in_the_workspace_resumes_and_is_judged() {
    let env = setup().await;
    let ws = env.ws.path().to_string_lossy().to_string();
    let s = ok(
        &env,
        &[
            "session",
            "new",
            "--with",
            "claude-code",
            "--with",
            "m",
            "--judge",
            "j",
            "--workspace",
            &ws,
        ],
    )
    .await;
    assert_eq!(s["participants"][0]["kind"], "agent", "{s}");
    assert!(s["participants"][1]["kind"].is_null());
    assert_eq!(s["workspace"]["access"], "read");

    // Turn 1: the message alone, in the workspace, read-only, no Lexi key.
    let o = lexi_run(&env, &["session", "send", "First question"]).await;
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(stderr(&o).contains("› Read README.md"), "{}", stderr(&o));
    assert!(stdout(&o).contains("2 steps · ~$0.10"), "{}", stdout(&o));
    let s = ok(&env, &["session", "show"]).await;
    let a = reply(&s["turns"][0], "p1");
    assert_eq!(a["status"], "done", "{a}");
    assert_eq!(a["text"], "Answer: First question");
    assert_eq!(a["steps"], json!(["Read README.md", "Bash ls -la"]));
    assert_eq!(a["agent"]["session_id"], "sess-1");
    assert_eq!(a["agent"]["cost_usd"], 0.1);
    assert_eq!(a["stats"]["input_tokens"], 100);
    assert!(a["stats"]["first_token_ms"].is_u64(), "{a}");
    let c = &calls(&env)[0];
    assert_eq!(c["stdin"], "First question");
    let canon = std::fs::canonicalize(env.ws.path()).unwrap();
    assert_eq!(
        std::fs::canonicalize(c["cwd"].as_str().unwrap()).unwrap(),
        canon
    );
    let argv: Vec<&str> = c["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(
        argv.windows(2).any(|w| w == ["--permission-mode", "plan"]),
        "{argv:?}"
    );
    assert!(!argv.contains(&"--resume"), "{argv:?}");
    assert_eq!(c["anthropic_key"], false, "Lexi's key reached the agent");

    // Turn 2: it resumes its session; this turn's cost is the difference.
    ok(&env, &["session", "send", "Second"]).await;
    let c = &calls(&env)[1];
    let argv: Vec<&str> = c["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(
        argv.windows(2).any(|w| w == ["--resume", "sess-1"]),
        "{argv:?}"
    );
    assert_eq!(c["stdin"], "Second");
    let s = ok(&env, &["session", "show"]).await;
    assert_eq!(reply(&s["turns"][1], "p1")["agent"]["cost_usd"], 0.15);

    // Carried on from the model's answer: the agent is told so.
    ok(
        &env,
        &["session", "continue", "--turn", "2", "--with", "p2"],
    )
    .await;
    ok(&env, &["session", "send", "Third"]).await;
    let stdin = calls(&env)[2]["stdin"].as_str().unwrap().to_string();
    assert!(
        stdin.starts_with("[The conversation continued from another answer"),
        "{stdin}"
    );
    assert!(
        stdin.contains("from m") && stdin.ends_with("Third"),
        "{stdin}"
    );

    // The judge reads its steps.
    let j = ok(&env, &["session", "judge"]).await;
    assert_eq!(j["status"], "done", "{j}");
    let jb: Vec<Value> = env
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/j/messages")
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect();
    let input = jb[0]["messages"][0]["content"].to_string();
    assert!(input.contains("What it did to answer (2 steps"), "{input}");

    // It manages its own context.
    let u = ok(&env, &["session", "usage"]).await;
    assert_eq!(u["agents"], json!(["claude-code"]), "{u}");
}

#[tokio::test]
async fn agent_failures_are_kept_and_explained() {
    let env = setup().await;
    let ws = env.ws.path().to_string_lossy().to_string();
    // An agent can't judge.
    let o = lexi_run(
        &env,
        &["session", "new", "--with", "m", "--judge", "claude-code"],
    )
    .await;
    assert!(!o.status.success());
    assert!(stderr(&o).contains("can't be the judge"), "{}", stderr(&o));
    // Without a workspace it answers in a folder of its own; once there is
    // one, it starts afresh there (its session belonged to the other folder).
    ok(&env, &["session", "new", "--with", "claude-code"]).await;
    let t = any(&env, &["session", "send", "Hi"]).await;
    assert_eq!(t["turn"]["replies"][0]["status"], "done", "{t}");

    ok(&env, &["session", "edit", "--workspace", &ws]).await;
    // (FAIL first: until the agent has run once, it's sent the conversation
    // so far, which would carry the CRASH word along.)
    for (msg, want) in [
        ("FAIL now", "Reached the maximum number of turns"),
        ("CRASH now", "boom: not signed in"),
    ] {
        let t = any(&env, &["session", "send", msg]).await;
        let r = &t["turn"]["replies"][0];
        assert_eq!(r["status"], "error", "{r}");
        assert!(r["error"].as_str().unwrap().contains(want), "{r}");
    }
    // A denied action is listed.
    let o = lexi_run(&env, &["session", "send", "DENY please"]).await;
    assert!(
        stdout(&o).contains("[denied, since nobody could approve it: Bash]"),
        "{}",
        stdout(&o)
    );
    // Silence past the time limit ends the run.
    lexi_run(&env, &["config", "set", "request_timeout", "1"]).await;
    let start = std::time::Instant::now();
    let t = any(&env, &["session", "send", "HANG"]).await;
    let r = &t["turn"]["replies"][0];
    assert!(
        r["error"]
            .as_str()
            .unwrap()
            .contains("sent nothing for 1 s"),
        "{r}"
    );
    assert!(start.elapsed().as_secs() < 20);
}

#[tokio::test]
async fn naming_a_shipped_agent_adds_its_provider() {
    let home = seeded_home();
    let ws = tempfile::tempdir().unwrap();
    let mut cmd = lexi(home.path());
    cmd.args([
        "--json",
        "session",
        "new",
        "--with",
        "claude-code",
        "--workspace",
        &ws.path().to_string_lossy(),
    ]);
    let o = run(cmd).await;
    assert!(o.status.success(), "{}", stderr(&o));
    let s: Value = serde_json::from_str(stdout(&o).trim()).unwrap();
    assert_eq!(s["participants"][0]["kind"], "agent");
    let cfg = std::fs::read_to_string(home.path().join("providers/providers-config.yaml")).unwrap();
    assert!(cfg.contains("claude-code"), "{cfg}");
    // It's ready without a key: it uses its own sign-in.
    let mut cmd = lexi(home.path());
    cmd.args(["--json", "providers", "keys", "list", "claude-code"]);
    let o = run(cmd).await;
    assert!(o.status.success(), "{}", stderr(&o));
    let k: Value = serde_json::from_str(stdout(&o).trim()).unwrap();
    assert_eq!(k["ready"], true, "{k}");
    assert_eq!(k["agent"], true);
    // `lexi agents` lists it (installed or not, here).
    let mut cmd = lexi(home.path());
    cmd.args(["--json", "agents"]);
    let o = run(cmd).await;
    assert!(o.status.success(), "{}", stderr(&o));
    let a: Value = serde_json::from_str(stdout(&o).trim()).unwrap();
    let cc = a
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == "claude-code")
        .unwrap();
    assert_eq!(cc["providers"], json!(["claude-code"]));
}

#[tokio::test]
async fn codex_answers_beside_claude_code_and_resumes_its_thread() {
    let env = setup().await;
    let ws = env.ws.path().to_string_lossy().to_string();
    let s = ok(
        &env,
        &[
            "session",
            "new",
            "--with",
            "codex",
            "--with",
            "claude-code",
            "--workspace",
            &ws,
        ],
    )
    .await;
    assert_eq!(s["participants"][0]["kind"], "agent", "{s}");
    let t = ok(&env, &["session", "send", "First question"]).await;
    let c = reply(&t["turn"], "p1");
    assert_eq!(c["status"], "done", "{c}");
    // Whole messages: the last is the answer.
    assert_eq!(c["text"], "Codex: First question");
    assert_eq!(c["steps"], json!(["Ran bash -lc ls"]));
    assert_eq!(c["agent"]["session_id"], "thr-1");
    assert_eq!(c["stats"]["output_tokens"], 40);
    assert!(c["stats"]["first_token_ms"].is_u64(), "{c}");
    assert_eq!(reply(&t["turn"], "p2")["status"], "done");

    let codex_calls = || -> Vec<Value> {
        calls(&env)
            .into_iter()
            .filter(|c| c["agent"] == "codex")
            .collect()
    };
    let first = &codex_calls()[0];
    let argv: Vec<&str> = first["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(
        argv,
        [
            "--sandbox",
            "read-only",
            "--json",
            "--skip-git-repo-check",
            "-"
        ],
        "{argv:?}"
    );
    assert_eq!(first["stdin"], "First question");
    assert_eq!(first["keys"], json!([]), "Lexi's keys reached Codex");

    // The next turn resumes its thread: --sandbox before `resume`, the rest after.
    ok(&env, &["session", "send", "Second"]).await;
    let second = &codex_calls()[1];
    let argv: Vec<&str> = second["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(
        argv,
        [
            "--sandbox",
            "read-only",
            "resume",
            "thr-1",
            "--json",
            "--skip-git-repo-check",
            "-"
        ],
        "{argv:?}"
    );

    // A failed turn says why.
    let t = any(&env, &["session", "send", "FAIL please"]).await;
    let c = reply(&t["turn"], "p1");
    assert_eq!(c["status"], "error");
    assert_eq!(c["error"], "You've hit your usage limit.");
}

/// `git -C dir args…` (a test repository's own commands), its output.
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

/// The workspace as a git repository with one commit (its README).
fn git_repo(ws: &Path) {
    git(ws, &["init", "-q"]);
    git(ws, &["config", "core.autocrlf", "false"]);
    git(ws, &["add", "-A"]);
    git(ws, &["commit", "-q", "-m", "start"]);
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p)
        .unwrap_or_default()
        .replace('\r', "")
}

fn same_dir(a: &str, b: &Path) -> bool {
    std::fs::canonicalize(a).ok() == std::fs::canonicalize(b).ok()
}

#[tokio::test]
async fn agents_that_write_change_their_own_worktrees_and_apply_into_the_workspace() {
    let env = setup().await;
    let ws_dir = env.ws.path().to_path_buf();
    git_repo(&ws_dir);
    let ws = ws_dir.to_string_lossy().to_string();
    let s = ok(
        &env,
        &[
            "session",
            "new",
            "--with",
            "claude-code",
            "--with",
            "codex",
            "--workspace",
            &ws,
            "--access",
            "write",
            "--judge",
            "j",
        ],
    )
    .await;
    let id = s["id"].as_str().unwrap().to_string();
    assert_eq!(s["workspace"]["access"], "write", "{s}");

    let t = ok(
        &env,
        &["session", "send", "Add notes\nWRITE notes.txt hello"],
    )
    .await;
    let work = env.home.path().join("sessions").join(&id).join("work");
    for (pid, who) in [("p1", "claude"), ("p2", "codex")] {
        let r = reply(&t["turn"], pid);
        assert_eq!(r["status"], "done", "{r}");
        let a = &r["artifacts"][0];
        assert_eq!(a["type"], "diff", "{r}");
        assert_eq!(
            (a["files"].as_u64(), a["insertions"].as_u64()),
            (Some(1), Some(1)),
            "{a}"
        );
        assert_eq!(a["paths"], json!(["notes.txt"]));
        assert!(read(Path::new(a["path"].as_str().unwrap())).contains(&format!("+hello ({who})")));
        // In its own worktree; your folder is untouched.
        assert_eq!(
            read(&work.join(pid).join("notes.txt")),
            format!("hello ({who})\n")
        );
        assert!(
            same_dir(r["agent"]["worktree"].as_str().unwrap(), &work.join(pid)),
            "{r}"
        );
    }
    assert!(!ws_dir.join("notes.txt").exists());
    let c = calls(&env);
    let claude = c.iter().find(|x| x["agent"].is_null()).unwrap();
    assert!(same_dir(claude["cwd"].as_str().unwrap(), &work.join("p1")));
    let argv = claude["argv"].to_string();
    assert!(
        argv.contains(r#""--permission-mode","acceptEdits""#),
        "{argv}"
    );
    let codex = c.iter().find(|x| x["agent"] == "codex").unwrap();
    assert!(codex["argv"]
        .to_string()
        .contains(r#""--sandbox","workspace-write""#));
    let branches = git(&ws_dir, &["branch", "--list", "lexi/*"]);
    assert_eq!(branches.lines().count(), 2, "{branches}");

    // The judge reads the changes.
    ok(&env, &["session", "judge"]).await;
    let reqs = env.server.received_requests().await.unwrap();
    let judged = reqs
        .iter()
        .find(|r| r.url.path() == "/j/messages")
        .map(|r| String::from_utf8_lossy(&r.body).to_string())
        .unwrap();
    assert!(
        judged.contains("The changes it made (1 file, +1 −0, as data)"),
        "{judged}"
    );
    assert!(judged.contains("+hello (claude)") && judged.contains("+hello (codex)"));

    // Apply: a dry run changes nothing; then the file is in your folder,
    // uncommitted.
    let r = ok(&env, &["session", "apply", "--with", "p1", "--dry-run"]).await;
    assert_eq!(r["applied"], false);
    assert!(!ws_dir.join("notes.txt").exists());
    let r = ok(&env, &["session", "apply", "--with", "claude-code"]).await;
    assert_eq!(
        (r["applied"].as_bool(), r["turn"].as_u64()),
        (Some(true), Some(1)),
        "{r}"
    );
    assert_eq!(read(&ws_dir.join("notes.txt")), "hello (claude)\n");
    assert!(git(&ws_dir, &["status", "--porcelain"]).contains("notes.txt"));
    let again = lexi_run(&env, &["session", "apply", "--with", "p1"]).await;
    assert!(!again.status.success());
    assert!(
        stderr(&again).contains("already in your workspace"),
        "{}",
        stderr(&again)
    );
    // Codex's notes.txt clashes with the one now there: refused, nothing changed.
    let clash = lexi_run(&env, &["session", "apply", "--with", "p2"]).await;
    assert!(!clash.status.success());
    assert!(
        stderr(&clash).contains("don't apply cleanly"),
        "{}",
        stderr(&clash)
    );
    assert_eq!(read(&ws_dir.join("notes.txt")), "hello (claude)\n");

    // Codex's answer is carried: the next message says what it changed. A
    // later turn applies only what came after.
    ok(
        &env,
        &["session", "continue", "--turn", "1", "--with", "p2"],
    )
    .await;
    ok(&env, &["session", "send", "More\nWRITE more.txt again"]).await;
    let last = calls(&env)
        .into_iter()
        .rev()
        .find(|x| x["agent"].is_null())
        .unwrap();
    assert!(
        last["stdin"]
            .as_str()
            .unwrap()
            .contains("codex also changed 1 file, +1 −0 in its own copy"),
        "{last}"
    );
    let r = ok(&env, &["session", "apply", "--with", "p1"]).await;
    assert_eq!(r["paths"], json!(["more.txt"]), "{r}");
    assert_eq!(read(&ws_dir.join("more.txt")), "again (claude)\n");

    // Deleting the session removes its worktrees and branches.
    ok(&env, &["session", "rm", &id]).await;
    assert!(git(&ws_dir, &["branch", "--list", "lexi/*"])
        .trim()
        .is_empty());
    let wts = git(&ws_dir, &["worktree", "list", "--porcelain"]);
    assert_eq!(
        wts.lines().filter(|l| l.starts_with("worktree ")).count(),
        1,
        "{wts}"
    );
}

#[tokio::test]
async fn write_access_needs_a_git_repository() {
    let env = setup().await;
    let ws = env.ws.path().to_string_lossy().to_string();
    let o = lexi_run(
        &env,
        &[
            "session",
            "new",
            "--with",
            "claude-code",
            "--workspace",
            &ws,
            "--access",
            "write",
        ],
    )
    .await;
    assert!(!o.status.success());
    assert!(
        stderr(&o).contains("isn't in a git repository"),
        "{}",
        stderr(&o)
    );
    // A read session can be switched to write once it is one.
    ok(
        &env,
        &[
            "session",
            "new",
            "--with",
            "claude-code",
            "--workspace",
            &ws,
        ],
    )
    .await;
    git_repo(env.ws.path());
    let s = ok(&env, &["session", "edit", "--access", "write"]).await;
    assert_eq!(s["workspace"]["access"], "write", "{s}");
}

#[tokio::test]
async fn a_workspace_inside_a_repository_maps_to_the_same_folder_in_the_worktree() {
    let env = setup().await;
    let repo = env.ws.path();
    std::fs::create_dir(repo.join("app")).unwrap();
    std::fs::write(repo.join("app/main.txt"), "main\n").unwrap();
    git_repo(repo);
    let sub = repo.join("app").to_string_lossy().to_string();
    let s = ok(
        &env,
        &[
            "session",
            "new",
            "--with",
            "claude-code",
            "--workspace",
            &sub,
            "--access",
            "write",
        ],
    )
    .await;
    let id = s["id"].as_str().unwrap().to_string();
    let t = ok(&env, &["session", "send", "WRITE new.txt x"]).await;
    let r = reply(&t["turn"], "p1");
    assert_eq!(r["artifacts"][0]["paths"], json!(["app/new.txt"]), "{r}");
    let wt = env
        .home
        .path()
        .join("sessions")
        .join(&id)
        .join("work/p1/app");
    assert!(same_dir(calls(&env)[0]["cwd"].as_str().unwrap(), &wt));
    ok(&env, &["session", "apply", "--with", "p1"]).await;
    assert_eq!(read(&repo.join("app/new.txt")), "x (claude)\n");
}

#[tokio::test]
async fn without_a_workspace_agents_answer_in_folders_of_their_own_and_attach_what_they_make() {
    let env = setup().await;
    let s = ok(
        &env,
        &[
            "session",
            "new",
            "--with",
            "claude-code",
            "--with",
            "codex",
            "--with",
            "m",
            "--judge",
            "j",
        ],
    )
    .await;
    let id = s["id"].as_str().unwrap().to_string();
    let own = env.home.path().join("sessions").join(&id).join("own");
    let msg =
        "Draw it\nWRITE chart.svg <svg xmlns='http://www.w3.org/2000/svg'/>\nWRITE notes.txt tall";
    let t = ok(&env, &["session", "send", msg]).await;
    for (pid, who) in [("p1", "claude"), ("p2", "codex")] {
        let r = reply(&t["turn"], pid);
        assert_eq!(r["status"], "done", "{r}");
        assert!(r["agent"]["workspace"].is_null(), "{r}");
        assert!(
            same_dir(r["agent"]["folder"].as_str().unwrap(), &own.join(pid)),
            "{r}"
        );
        let arts = r["artifacts"].as_array().unwrap();
        assert_eq!(arts.len(), 2, "{r}");
        let img = arts.iter().find(|a| a["type"] == "image").unwrap();
        assert_eq!(
            (img["name"].as_str(), img["media_type"].as_str()),
            (Some("chart.svg"), Some("image/svg+xml"))
        );
        let path = Path::new(img["path"].as_str().unwrap());
        assert_eq!(
            path.file_name().unwrap().to_string_lossy(),
            format!("t1-{pid}-chart.svg")
        );
        assert!(read(path).contains(&format!(
            "<svg xmlns='http://www.w3.org/2000/svg'/> ({who})"
        )));
        let file = arts.iter().find(|a| a["type"] == "file").unwrap();
        assert_eq!(file["name"], "notes.txt", "{r}");
        assert_eq!(file["size"], json!(format!("tall ({who})\n").len()));
    }
    // Each was run in its folder with leave to write there, and told it's
    // answering in a chat.
    let c = calls(&env);
    let claude = c.iter().find(|x| x["agent"].is_null()).unwrap();
    assert!(
        claude["argv"].to_string().contains("acceptEdits"),
        "{claude}"
    );
    assert!(same_dir(claude["cwd"].as_str().unwrap(), &own.join("p1")));
    assert!(claude["stdin"]
        .as_str()
        .unwrap()
        .starts_with("[You're answering in a chat"));
    let codex = c.iter().find(|x| x["agent"] == "codex").unwrap();
    assert!(
        codex["argv"].to_string().contains("workspace-write"),
        "{codex}"
    );
    assert!(same_dir(codex["cwd"].as_str().unwrap(), &own.join("p2")));
    assert!(codex["stdin"]
        .as_str()
        .unwrap()
        .starts_with("[You're answering in a chat"));

    // The judge reads the drawing and the file as data (no in:image needed).
    let j = ok(&env, &["session", "judge"]).await;
    assert_eq!(j["status"], "done", "{j}");
    let jb: Vec<Value> = env
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/j/messages")
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect();
    let input = jb[0]["messages"][0]["content"].to_string();
    assert!(
        input.contains("The picture it drew, as SVG, chart.svg"),
        "{input}"
    );
    assert!(input.contains("The file it made, notes.txt"), "{input}");

    // Turn 2: it resumes in the same folder, without the note again; only
    // what changed is attached.
    let before = calls(&env).len();
    let t = ok(&env, &["session", "send", "Again\nWRITE chart.svg <svg/>"]).await;
    let r = reply(&t["turn"], "p1");
    let arts = r["artifacts"].as_array().unwrap();
    assert_eq!(arts.len(), 1, "{r}");
    assert!(arts[0]["path"]
        .as_str()
        .unwrap()
        .ends_with("t2-p1-chart.svg"));
    let c = calls(&env);
    let claude = c[before..].iter().find(|x| x["agent"].is_null()).unwrap();
    assert!(claude["argv"].to_string().contains("--resume"), "{claude}");
    assert!(!claude["stdin"]
        .as_str()
        .unwrap()
        .contains("answering in a chat"));
    // Turn 1's copy is kept as it was.
    let first = own.parent().unwrap().join("files/t1-p1-chart.svg");
    assert!(read(&first).contains("xmlns"));

    // A removed agent's folder goes with it.
    ok(&env, &["session", "edit", "--remove", "p1"]).await;
    assert!(!own.join("p1").exists());
    assert!(own.join("p2").exists());
}

#[tokio::test]
async fn an_agent_named_with_a_lexi_key_bills_it_instead_of_its_sign_in() {
    let env = setup().await;
    // An agent's provider can be added up front; anything else is refused.
    let a = ok(&env, &["agents", "add", "claude-code"]).await;
    assert_eq!(
        a,
        json!({ "agent": "claude-code", "added": false }),
        "setup adds it"
    );
    let o = lexi_run(&env, &["agents", "add", "openai"]).await;
    assert!(!o.status.success());
    assert!(
        stderr(&o).contains("isn't a coding agent"),
        "{}",
        stderr(&o)
    );
    for (p, v) in [
        ("claude-code#work", "sk-ant-work"),
        ("codex#work", "sk-codex-work"),
    ] {
        ok(&env, &["providers", "api-key", "set", p, "-v", v]).await;
    }
    // A request that names no key still uses the agent's sign-in.
    let k = ok(&env, &["providers", "keys", "list", "claude-code"]).await;
    assert_eq!(k["uses"], json!({ "signin": true }), "{k}");

    let s = ok(
        &env,
        &[
            "session",
            "new",
            "--with",
            "claude-code#work",
            "--with",
            "codex#work",
            "--with",
            "claude-code",
        ],
    )
    .await;
    assert_eq!(s["participants"][0]["label"], "claude-code#work", "{s}");
    let t = ok(&env, &["session", "send", "Hi"]).await;
    assert_eq!(reply(&t["turn"], "p1")["key"], "work");
    let c = calls(&env);
    let claude: Vec<&Value> = c.iter().filter(|x| x["agent"].is_null()).collect();
    let keys: Vec<&Value> = claude.iter().map(|x| &x["anthropic_key_value"]).collect();
    // Lexi's own ANTHROPIC_API_KEY never reaches it; the named key does.
    assert!(keys.contains(&&json!("sk-ant-work")), "{keys:?}");
    assert!(keys.contains(&&Value::Null), "{keys:?}");
    assert!(!keys.contains(&&json!("sk-ant-lexi")), "{keys:?}");
    let codex = c.iter().find(|x| x["agent"] == "codex").unwrap();
    assert_eq!(codex["codex_key_value"], "sk-codex-work", "{codex}");
    assert_eq!(codex["keys"], json!(["CODEX_API_KEY"]), "{codex}");
    // The key never shows in what's saved.
    let saved = std::fs::read_to_string(
        env.home
            .path()
            .join("sessions")
            .join(s["id"].as_str().unwrap())
            .join("session.json"),
    )
    .unwrap();
    assert!(!saved.contains("sk-ant-work") && !saved.contains("sk-codex-work"));

    // A key that isn't there fails that participant, saying so.
    ok(
        &env,
        &[
            "session",
            "new",
            "--with",
            "claude-code#nope",
            "--with",
            "m",
        ],
    )
    .await;
    let t = any(&env, &["session", "send", "Hi"]).await;
    let r = reply(&t["turn"], "p1");
    assert_eq!(r["status"], "error", "{r}");
    assert!(r["error"].as_str().unwrap().contains("nope"), "{r}");
}

#[tokio::test]
async fn agents_parallel_limits_how_many_run_at_once() {
    let env = setup().await;
    let o = lexi_run(&env, &["config", "set", "agents_parallel", "0"]).await;
    assert!(!o.status.success());
    assert!(stderr(&o).contains("from 1"), "{}", stderr(&o));
    ok(&env, &["config", "set", "agents_parallel", "1"]).await;
    ok(
        &env,
        &[
            "session",
            "new",
            "--with",
            "claude-code",
            "--with",
            "codex",
            "--with",
            "m",
        ],
    )
    .await;
    let o = lexi_run(&env, &["session", "send", "Hi"]).await;
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("Waiting: one agent runs at a time (agents_parallel)"),
        "{}",
        stderr(&o)
    );
}
