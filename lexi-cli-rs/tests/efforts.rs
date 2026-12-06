//! Efforts (`docs/efforts-design.md`, step E1): one change in a repository
//! of yours, made by an agent (the fake Claude Code,
//! tests/fixtures/fake_claude.py) in a worktree under `.git/lexi/`, and
//! shipped to a local bare "remote", with tests/fixtures/fake_gh.py as
//! GitHub's CLI. No real agent runs, and nothing leaves the machine.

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

fn git(dir: &Path, args: &[&str]) -> String {
    let o = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git");
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

struct Env {
    home: tempfile::TempDir,
    _dirs: tempfile::TempDir,
    repo: PathBuf,
    remote: PathBuf,
    agent_log: PathBuf,
    gh_log: PathBuf,
}

/// A home whose claude-code runs the fake and whose `gh` is the fake; your
/// repository (`app`, on `main`, as "You") with a bare `origin`.
fn setup() -> Env {
    let home = seeded_home();
    std::fs::create_dir_all(home.path().join("agents")).unwrap();
    std::fs::write(
        home.path().join("agents/agents.yaml"),
        format!(
            "agents:\n  claude-code:\n    command: ['{py}', '{c}']\n  codex:\n    command: ['{py}', '{x}']\n",
            py = python(),
            c = fixture("fake_claude.py"),
            x = fixture("fake_codex.py")
        ),
    )
    .unwrap();
    let cfg_path = home.path().join("config.json");
    let mut cfg: Value = std::fs::read_to_string(&cfg_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| json!({}));
    cfg["gh_command"] = json!([python(), fixture("fake_gh.py")]);
    std::fs::write(&cfg_path, cfg.to_string()).unwrap();

    let dirs = tempfile::tempdir().unwrap();
    let remote = dirs.path().join("remote.git");
    let repo = dirs.path().join("app");
    std::fs::create_dir_all(&repo).unwrap();
    git(dirs.path(), &["init", "-q", "--bare", "remote.git"]);
    std::fs::write(repo.join("README.md"), "# App\n").unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    for (k, v) in [
        ("user.name", "You"),
        ("user.email", "you@example.com"),
        ("core.autocrlf", "false"),
        ("commit.gpgsign", "false"),
    ] {
        git(&repo, &["config", k, v]);
    }
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "start"]);
    git(
        &repo,
        &["remote", "add", "origin", &remote.to_string_lossy()],
    );
    git(&repo, &["push", "-q", "origin", "main"]);
    let agent_log = home.path().join("agent-log.jsonl");
    let gh_log = home.path().join("gh-log.jsonl");
    Env {
        home,
        _dirs: dirs,
        repo,
        remote,
        agent_log,
        gh_log,
    }
}

impl Env {
    fn repo_arg(&self) -> String {
        self.repo.to_string_lossy().to_string()
    }
}

async fn lexi_run(env: &Env, args: &[&str], vars: &[(&str, &str)]) -> std::process::Output {
    let mut cmd = lexi(env.home.path());
    for (k, v) in vars {
        cmd.env(k, v);
    }
    let repo = env.repo_arg();
    cmd.args(args);
    if args.contains(&"effort") {
        cmd.args(["--repo", &repo]);
    }
    cmd.env("FAKE_AGENT_LOG", &env.agent_log)
        .env("FAKE_GH_LOG", &env.gh_log)
        .env_remove("ANTHROPIC_API_KEY");
    run(cmd).await
}

async fn any_with(env: &Env, args: &[&str], vars: &[(&str, &str)]) -> (bool, Value) {
    let mut a = vec!["--json"];
    a.extend_from_slice(args);
    let o = lexi_run(env, &a, vars).await;
    let v = serde_json::from_str(stdout(&o).trim())
        .unwrap_or_else(|_| panic!("{args:?}: {} {}", stdout(&o), stderr(&o)));
    (o.status.success(), v)
}

async fn ok(env: &Env, args: &[&str]) -> Value {
    let (good, v) = any_with(env, args, &[]).await;
    assert!(good, "{args:?}: {v}");
    v
}

async fn fails(env: &Env, args: &[&str]) -> String {
    let o = lexi_run(env, args, &[]).await;
    assert!(!o.status.success(), "{args:?} succeeded: {}", stdout(&o));
    stderr(&o)
}

fn lines(p: &Path) -> Vec<Value> {
    std::fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn same_dir(a: &str, b: &Path) -> bool {
    std::fs::canonicalize(a).ok() == std::fs::canonicalize(b).ok()
}

/// `git -C remote …` on a branch that may not be there.
/// The effort folders under Lexi's worktrees (`worktrees/<repo>-<id>/<effort>`).
fn worktree_dirs(env: &Env) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for repo in std::fs::read_dir(env.home.path().join("worktrees"))
        .into_iter()
        .flatten()
        .flatten()
    {
        out.push(repo.path());
        for e in std::fs::read_dir(repo.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            out.push(e.path());
        }
    }
    out
}

fn remote_has(env: &Env, branch: &str) -> bool {
    std::process::Command::new("git")
        .arg("-C")
        .arg(&env.remote)
        .args([
            "rev-parse",
            "--verify",
            "-q",
            &format!("refs/heads/{branch}"),
        ])
        .output()
        .unwrap()
        .status
        .success()
}

#[tokio::test]
async fn an_effort_runs_an_agent_on_its_own_branch_and_ships_one_pull_request() {
    let env = setup();
    let base = git(&env.repo, &["rev-parse", "HEAD"]);

    // Your repository, only once you've said agents may work there.
    let e = fails(
        &env,
        &["effort", "start", "Add notes\nWRITE notes.txt hello"],
    )
    .await;
    assert!(
        e.contains("Let agents work in") || e.contains("haven't been allowed"),
        "{e}"
    );

    let o = lexi_run(
        &env,
        &[
            "effort",
            "start",
            "Add notes\nWRITE notes.txt hello",
            "--agent",
            "claude-code",
            "--yes",
        ],
        &[],
    )
    .await;
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        stdout(&o).contains("[committed 1 file, +1 −0 on lexi/add-notes/claude-code]"),
        "{}",
        stdout(&o)
    );
    assert!(stderr(&o).contains("effort add-notes"), "{}", stderr(&o));

    let e = ok(&env, &["effort", "show"]).await;
    assert_eq!(e["name"], "add-notes");
    assert_eq!(e["status"], "open");
    assert_eq!(e["base"], json!({ "branch": "main", "commit": base }));
    let a = &e["attempts"][0];
    assert_eq!(a["branch"], "lexi/add-notes/claude-code");
    assert_eq!(
        (&a["commits"], &a["files"], &a["paths"], &a["status"]),
        (&json!(1), &json!(1), &json!(["notes.txt"]), &json!("done")),
        "{a}"
    );
    // Its worktree is in Lexi's home (not inside .git, where agents can't
    // write), out of your way; the effort's record is in .git/lexi/.
    let wt = PathBuf::from(a["worktree"].as_str().unwrap());
    let wts = std::fs::canonicalize(env.home.path().join("worktrees")).unwrap();
    assert!(
        std::fs::canonicalize(&wt).unwrap().starts_with(&wts)
            && wt.ends_with("add-notes/claude-code"),
        "{}",
        wt.display()
    );
    assert!(!wt.to_string_lossy().contains(".git"), "{}", wt.display());
    assert!(env
        .repo
        .join(".git/lexi/efforts/add-notes/effort.json")
        .exists());
    let call = &lines(&env.agent_log)[0];
    assert!(same_dir(call["cwd"].as_str().unwrap(), &wt), "{call}");
    assert!(call["argv"].to_string().contains("acceptEdits"), "{call}");
    let told = call["stdin"].as_str().unwrap();
    assert!(
        told.contains("Don't push") && told.contains("lexi/add-notes/claude-code"),
        "{told}"
    );
    // Your working copy and branch are as they were.
    assert_eq!(git(&env.repo, &["status", "--porcelain"]), "");
    assert_eq!(git(&env.repo, &["rev-parse", "HEAD"]), base);
    assert_eq!(git(&env.repo, &["symbolic-ref", "--short", "HEAD"]), "main");
    // Lexi's commit says where it came from.
    let msg = git(
        &env.repo,
        &[
            "log",
            "-1",
            "--format=%an%n%B",
            "lexi/add-notes/claude-code",
        ],
    );
    assert!(msg.starts_with("Lexi\nturn 1: Add notes\n"), "{msg}");
    for t in [
        "Lexi-Effort: add-notes",
        "Lexi-Agent: claude-code",
        "Lexi-Round: 1",
    ] {
        assert!(msg.contains(t), "{msg}");
    }
    let list = ok(&env, &["effort", "list"]).await;
    assert_eq!(list[0]["name"], "add-notes");

    // More: the agent commits this one itself; the turn's diff has it.
    let e = ok(
        &env,
        &[
            "effort",
            "continue",
            "More\nWRITE more.txt again\nCOMMIT add more.txt",
        ],
    )
    .await;
    let a = &e["attempts"][0];
    assert_eq!(
        (&a["commits"], &a["files"], &a["turns"]),
        (&json!(2), &json!(2), &json!(2)),
        "{a}"
    );
    let task = ok(
        &env,
        &["agents", "tasks", "show", a["task"].as_str().unwrap()],
    )
    .await;
    let t2 = &task["turns"][1];
    assert_eq!(t2["diff"]["paths"], json!(["more.txt"]), "{t2}");
    assert_eq!(
        git(
            &env.repo,
            &["log", "-1", "--format=%an %s", "lexi/add-notes/claude-code"]
        ),
        "Agent add more.txt"
    );

    // Ship: say what it'd do; ask first; then push and open the PR.
    let plan = ok(&env, &["effort", "ship", "--dry-run"]).await;
    assert_eq!(
        (
            &plan["branch"],
            &plan["base"],
            &plan["pr"],
            &plan["files"],
            &plan["commits"]
        ),
        (
            &json!("add-notes"),
            &json!("main"),
            &json!("new"),
            &json!(2),
            &json!(2)
        ),
        "{plan}"
    );
    assert!(!remote_has(&env, "add-notes"));
    let e = fails(&env, &["effort", "ship"]).await;
    assert!(e.contains("pass --yes"), "{e}");
    assert!(!remote_has(&env, "add-notes"));

    let r = ok(&env, &["effort", "ship", "--yes"]).await;
    assert_eq!(
        r["pr"],
        json!({ "url": "https://github.com/o/r/pull/7", "number": 7 })
    );
    assert!(remote_has(&env, "add-notes"));
    // One commit, by you, on the base, with the agent as co-author.
    let shipped = git(
        &env.remote,
        &["log", "-1", "--format=%an <%ae>%n%P%n%B", "add-notes"],
    );
    assert!(
        shipped.starts_with(&format!("You <you@example.com>\n{base}\nAdd notes\n")),
        "{shipped}"
    );
    for t in [
        "Co-authored-by: Claude <noreply@anthropic.com>",
        "Lexi-Effort: add-notes",
    ] {
        assert!(shipped.contains(t), "{shipped}");
    }
    assert_eq!(
        git(&env.remote, &["rev-parse", "add-notes^{tree}"]),
        git(
            &env.repo,
            &["rev-parse", "lexi/add-notes/claude-code^{tree}"]
        )
    );
    let gh = lines(&env.gh_log);
    assert_eq!(gh.len(), 1);
    let argv = gh[0]["argv"].to_string();
    for w in [
        r#""--base","main""#,
        r#""--head","add-notes""#,
        r#""--title","Add notes""#,
    ] {
        assert!(argv.contains(w), "{argv}");
    }
    let body = gh[0]["body"].as_str().unwrap();
    assert!(
        body.contains("WRITE notes.txt hello") && body.contains("Made with Lexi"),
        "{body}"
    );
    assert!(same_dir(gh[0]["cwd"].as_str().unwrap(), &env.repo));
    assert_eq!(ok(&env, &["effort", "show"]).await["status"], "shipped");
    let e = fails(&env, &["effort", "ship", "--yes"]).await;
    assert!(e.contains("nothing new to ship"), "{e}");

    // A review round: another turn, shipped as a commit on top.
    ok(
        &env,
        &["effort", "continue", "Fix the typo\nWRITE fix.txt x"],
    )
    .await;
    let r = ok(&env, &["effort", "ship", "--yes"]).await;
    assert_eq!(
        (&r["files"], &r["pr"]["number"]),
        (&json!(1), &json!(7)),
        "{r}"
    );
    let log = git(
        &env.remote,
        &["log", "--format=%s", &format!("{base}..add-notes")],
    );
    assert_eq!(log, "Fix the typo\nAdd notes");
    assert_eq!(lines(&env.gh_log).len(), 1, "the PR is updated by the push");
    assert_eq!(git(&env.repo, &["status", "--porcelain"]), "");

    // An attempt's task goes with its effort, not on its own.
    let task_id = ok(&env, &["effort", "show"]).await["attempts"][0]["task"]
        .as_str()
        .unwrap()
        .to_string();
    let e = fails(&env, &["agents", "tasks", "rm", &task_id]).await;
    assert!(e.contains("attempt of the effort add-notes"), "{e}");

    // Close: worktree and lexi/ branches go; the PR's branch stays.
    let e = ok(&env, &["effort", "close"]).await;
    assert_eq!(e["status"], "closed");
    assert!(!wt.exists());
    assert_eq!(git(&env.repo, &["branch", "--list", "lexi/*"]), "");
    assert!(!git(&env.repo, &["branch", "--list", "add-notes"]).is_empty());
    let err = fails(&env, &["effort", "continue", "-e", "add-notes", "More"]).await;
    assert!(err.contains("is closed"), "{err}");

    // Delete: the record and its task.
    ok(&env, &["effort", "rm", "add-notes"]).await;
    assert!(!env.repo.join(".git/lexi/efforts/add-notes").exists());
    assert!(fails(&env, &["agents", "tasks", "show", &task_id])
        .await
        .contains("no task"));
    assert_eq!(ok(&env, &["effort", "list"]).await, json!([]));
}

#[tokio::test]
async fn shipping_keeps_commits_retries_the_pull_request_and_stops_safely() {
    let env = setup();
    let goal = "Add a\nWRITE a.txt one";

    // Nothing to ship until the agent has changed something.
    ok(
        &env,
        &[
            "effort",
            "start",
            "Just look",
            "--agent",
            "claude-code",
            "--yes",
        ],
    )
    .await;
    let e = fails(&env, &["effort", "ship", "--yes"]).await;
    assert!(e.contains("hasn't changed anything"), "{e}");
    let e = fails(&env, &["effort", "start", "x", "--base", "nope"]).await;
    assert!(e.contains("no branch nope"), "{e}");
    // Closing what was never shipped asks first.
    let e = fails(&env, &["effort", "close"]).await;
    assert!(e.contains("pass --yes"), "{e}");
    ok(
        &env,
        &[
            "effort",
            "close",
            "--yes",
            "--keep",
            "lexi/just-look/claude-code",
        ],
    )
    .await;
    assert!(!git(
        &env.repo,
        &["branch", "--list", "lexi/just-look/claude-code"]
    )
    .is_empty());

    // Its commits as they are, pushed without a PR.
    let e = ok(
        &env,
        &["effort", "start", goal, "--agent", "claude-code", "--yes"],
    )
    .await;
    assert_eq!(e["name"], "add-a");
    let head = e["attempts"][0]["head"].as_str().unwrap().to_string();
    let r = ok(
        &env,
        &["effort", "ship", "--keep-commits", "--no-pr", "--yes"],
    )
    .await;
    assert_eq!(r["pr"], Value::Null);
    assert_eq!(git(&env.remote, &["rev-parse", "add-a"]), head);
    assert!(lines(&env.gh_log).is_empty());
    // A later squashed ship still adds to it.
    ok(&env, &["effort", "continue", "Two\nWRITE b.txt two"]).await;
    ok(&env, &["effort", "ship", "--no-pr", "--yes"]).await;
    assert_eq!(
        git(&env.remote, &["rev-parse", "add-a~1"]),
        head,
        "added on top"
    );

    // The pull request can fail to open (gh not signed in): the push stands,
    // and shipping again opens it.
    ok(
        &env,
        &[
            "effort",
            "start",
            "Add c\nWRITE c.txt three",
            "--agent",
            "claude-code",
            "--yes",
        ],
    )
    .await;
    let (good, r) = any_with(&env, &["effort", "ship", "--yes"], &[("FAKE_GH_FAIL", "1")]).await;
    assert!(good, "{r}");
    assert_eq!(r["pr"], Value::Null);
    assert!(
        r["warnings"][0].as_str().unwrap().contains("gh auth login"),
        "{r}"
    );
    assert!(remote_has(&env, "add-c"));
    let pushed = git(&env.remote, &["rev-parse", "add-c"]);
    let r = ok(&env, &["effort", "ship", "--yes"]).await;
    assert_eq!(r["pr"]["number"], 7, "{r}");
    assert_eq!(git(&env.remote, &["rev-parse", "add-c"]), pushed);
    assert_eq!(ok(&env, &["effort", "list"]).await[0]["pr"]["number"], 7);

    // A branch of yours with the effort's name is never touched.
    git(&env.repo, &["branch", "add-d"]);
    ok(
        &env,
        &[
            "effort",
            "start",
            "Add d\nWRITE d.txt four",
            "--agent",
            "claude-code",
            "--yes",
        ],
    )
    .await;
    let e = ok(&env, &["effort", "show"]).await;
    assert_eq!(e["name"], "add-d-2", "the name avoids your branch");
    git(&env.repo, &["branch", "add-d-2"]);
    let e = fails(&env, &["effort", "ship", "--yes"]).await;
    assert!(e.contains("already a branch add-d-2"), "{e}");
    let r = ok(
        &env,
        &["effort", "ship", "--yes", "--no-pr", "--branch", "d-work"],
    )
    .await;
    assert_eq!(r["branch"], "d-work");
    assert!(remote_has(&env, "d-work"));
    assert_eq!(
        git(&env.repo, &["rev-parse", "add-d-2"]),
        git(&env.repo, &["rev-parse", "main"])
    );
}

/// An Anthropic-style stream that writes `text` (the judge's answer).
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
async fn agents_compete_are_checked_judged_picked_shipped_and_go_another_round() {
    let env = setup();
    let server = MockServer::start().await;
    let verdict = r#"{"ranking": ["A", "B"], "best": "A", "reasons": {"A": "solid", "B": "weaker"}, "scores": {"A": 9, "B": 5}}"#;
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

    // Two agents at once, each on its own branch.
    let o = lexi_run(
        &env,
        &[
            "effort",
            "start",
            "Add a\nWRITE a.txt one",
            "--compete",
            "claude-code,codex",
            "--yes",
        ],
        &[],
    )
    .await;
    assert!(o.status.success(), "{}", stderr(&o));
    let (out, err) = (stdout(&o), stderr(&o));
    assert!(
        out.contains("── claude-code ──") && out.contains("── codex ──"),
        "{out}"
    );
    assert!(
        err.contains("› [claude-code]") && err.contains("› [codex]"),
        "{err}"
    );
    let e = ok(&env, &["effort", "show"]).await;
    assert_eq!((&e["shape"], &e["round"]), (&json!("compete"), &json!(1)));
    let branches: Vec<&str> = e["attempts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["branch"].as_str().unwrap())
        .collect();
    assert_eq!(branches, ["lexi/add-a/claude-code", "lexi/add-a/codex"]);
    for a in e["attempts"].as_array().unwrap() {
        assert_eq!(
            (&a["commits"], &a["status"]),
            (&json!(1), &json!("done")),
            "{a}"
        );
    }
    assert_eq!(git(&env.repo, &["status", "--porcelain"]), "");
    let e = fails(&env, &["effort", "ship", "--yes"]).await;
    assert!(e.contains("pick one first"), "{e}");

    // The check: none until there's one to find or you say; then each
    // attempt's, in its worktree.
    let e = fails(&env, &["effort", "check", "--dry-run"]).await;
    assert!(e.contains("there's no check"), "{e}");
    std::fs::write(env.repo.join("package.json"), "{}").unwrap();
    let plan = ok(&env, &["effort", "check", "--dry-run"]).await;
    assert_eq!(
        (&plan["command"], &plan["source"]),
        (&json!("npm test"), &json!("detected from package.json"))
    );
    let e = fails(&env, &["effort", "check"]).await;
    assert!(e.contains("pass --yes"), "{e}");
    std::fs::remove_file(env.repo.join("package.json")).unwrap();
    let cmd = format!(
        "{} -c \"import sys; sys.exit(0 if 'claude' in open('a.txt').read() else 1)\"",
        python()
    );
    let (good, r) = any_with(&env, &["effort", "check", "--command", &cmd], &[]).await;
    assert!(!good, "one failed: {r}");
    let checks = r["checks"].as_array().unwrap();
    let status = |agent: &str| {
        checks
            .iter()
            .find(|c| c["agent"] == agent)
            .map(|c| (c["status"].clone(), c["merges"].clone()))
            .unwrap()
    };
    assert_eq!(status("claude-code").0, "pass");
    assert_eq!(status("codex").0, "fail");
    assert_ne!(
        status("codex").1,
        json!(false),
        "both merge (or git can't tell)"
    );
    let plan = ok(&env, &["effort", "check", "--dry-run"]).await;
    assert_eq!(plan["source"], "remembered");

    // The judge: blind, with each attempt's changes and check.
    let j = ok(&env, &["effort", "judge", "--judge", "j"]).await;
    assert_eq!(j["status"], "done", "{j}");
    let mut ranked: Vec<String> = j["ranking"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect();
    assert_eq!(j["best"], json!(ranked[0]));
    ranked.sort();
    assert_eq!(ranked, ["claude-code", "codex"]);
    let sent =
        String::from_utf8_lossy(&server.received_requests().await.unwrap()[0].body).to_string();
    for w in [
        "Add a",
        "passed",
        "failed (exit 1)",
        "+one (claude)",
        "+one (codex)",
    ] {
        assert!(sent.contains(w), "{w}: {sent}");
    }
    assert!(!sent.contains("claude-code"), "blind: {sent}");

    // Diffs, file by file: against the base, and attempt against attempt.
    let e = fails(&env, &["effort", "diff"]).await;
    assert!(e.contains("pick one first"), "{e}");
    let d = ok(&env, &["effort", "diff", "claude-code"]).await;
    let f = &d["files"][0];
    assert_eq!(
        (&f["path"], &f["status"], &d["against"]),
        (&json!("a.txt"), &json!("added"), &Value::Null),
        "{d}"
    );
    assert!(
        f["patch"].as_str().unwrap().contains("+one (claude)"),
        "{d}"
    );
    let d = ok(
        &env,
        &["effort", "diff", "codex", "--against", "claude-code"],
    )
    .await;
    let patch = d["files"][0]["patch"].as_str().unwrap();
    assert!(
        patch.contains("-one (claude)") && patch.contains("+one (codex)"),
        "{d}"
    );
    assert_eq!((&d["insertions"], &d["deletions"]), (&json!(1), &json!(1)));

    // Pick, and ship: the PR says how it was chosen.
    let e = ok(&env, &["effort", "pick", "claude-code"]).await;
    assert_eq!(e["result"]["branch"], "lexi/add-a/claude-code");
    let r = ok(&env, &["effort", "ship", "--yes"]).await;
    assert_eq!(r["agent"], "claude-code");
    let body = lines(&env.gh_log)[0]["body"].as_str().unwrap().to_string();
    for w in [
        "2 agents competed — claude-code (picked), codex",
        "claude-code passed, codex failed",
        "The judge (j",
    ] {
        assert!(body.contains(w), "{w}: {body}");
    }
    assert_eq!(
        git(&env.remote, &["rev-parse", "add-a^{tree}"]),
        git(&env.repo, &["rev-parse", "lexi/add-a/claude-code^{tree}"])
    );
    let r1 = git(&env.repo, &["rev-parse", "lexi/add-a/claude-code"]);

    // Round 2 from the review comments (the new ones), competing again from
    // the result.
    let e = ok(&env, &["effort", "round", "WRITE b.txt two", "--compete"]).await;
    assert_eq!((&e["round"], &e["result"]), (&json!(2), &Value::Null));
    let r2: Vec<&Value> = e["attempts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["round"] == 2)
        .collect();
    assert_eq!(r2.len(), 2);
    for a in &r2 {
        assert!(
            a["branch"].as_str().unwrap().starts_with("lexi/add-a/r2/"),
            "{a}"
        );
        assert_eq!(
            (&a["base"], &a["paths"]),
            (&json!(r1), &json!(["b.txt"])),
            "{a}"
        );
    }
    let told = lines(&env.agent_log)
        .last()
        .unwrap()
        .get("stdin")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let told = if told.is_empty() {
        // Codex's fake logs its message as `message`.
        lines(&env.agent_log).last().unwrap().to_string()
    } else {
        told
    };
    for w in [
        "Please handle the empty case",
        "@lead (review, changes requested): Close; see the notes",
        "@rev on a.txt:1: Name this better",
        "Now, round 2",
    ] {
        assert!(told.contains(w), "{w}: {told}");
    }
    assert!(!told.contains("An old note"), "{told}");
    assert_eq!(e["rounds"][0]["comments"], 3, "{}", e["rounds"]);

    ok(&env, &["effort", "pick", "codex"]).await;
    let r = ok(&env, &["effort", "ship", "--yes"]).await;
    assert_eq!(
        (&r["paths"], &r["agent"]),
        (&json!(["b.txt"]), &json!("codex")),
        "{r}"
    );
    assert_eq!(
        git(&env.remote, &["log", "--format=%s", "main..add-a"])
            .lines()
            .count(),
        2
    );
    assert_eq!(
        lines(&env.gh_log)
            .iter()
            .filter(|g| g["argv"][1] == "create")
            .count(),
        1
    );

    // Round 3: the picked agent alone, on your prompt only.
    let e = fails(&env, &["effort", "round", "--no-comments"]).await;
    assert!(e.contains("say what this round should do"), "{e}");
    let e = ok(
        &env,
        &[
            "effort",
            "round",
            "Polish\nWRITE c.txt three",
            "--no-comments",
        ],
    )
    .await;
    assert_eq!(e["round"], 3);
    let msg = git(
        &env.repo,
        &["log", "-1", "--format=%B", "lexi/add-a/r2/codex"],
    );
    assert!(
        msg.contains("Lexi-Round: 3") && msg.starts_with("turn 2: Polish"),
        "{msg}"
    );

    // Close: every round's worktrees and branches.
    ok(&env, &["effort", "close"]).await;
    assert_eq!(git(&env.repo, &["branch", "--list", "lexi/*"]), "");
    assert!(!worktree_dirs(&env).iter().any(|d| d.ends_with("add-a")));
}

#[tokio::test]
async fn agents_review_each_other_a_synthesis_competes_and_your_branch_can_win() {
    let env = setup();
    let server = MockServer::start().await;
    let verdict = r#"{"ranking": ["A", "B"], "best": "A", "reasons": {"A": "solid", "B": "weaker"}, "scores": {"A": 8, "B": 6}}"#;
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
    ok(
        &env,
        &[
            "effort",
            "start",
            "Add a\nWRITE a.txt one",
            "--compete",
            "claude-code,codex",
            "--yes",
        ],
    )
    .await;
    let before = lines(&env.agent_log).len();

    // Cross-review: each agent reads the other's work (only reading), under
    // the round's letters.
    let o = lexi_run(&env, &["effort", "review"], &[]).await;
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(stdout(&o).contains("reviews the others"), "{}", stdout(&o));
    let e = ok(&env, &["effort", "show"]).await;
    let letters = e["letters"]["1"].as_object().unwrap().clone();
    assert_eq!(letters.len(), 2);
    let letter_of = |id: &str| {
        letters
            .iter()
            .find(|(_, v)| *v == id)
            .map(|(k, _)| k.clone())
            .unwrap()
    };
    let reviews = e["reviews"].as_array().unwrap();
    assert_eq!(reviews.len(), 2);
    for rv in reviews {
        assert_eq!(rv["status"], "done", "{rv}");
        assert_eq!(
            rv["letter"],
            json!(letter_of(rv["reviewer"].as_str().unwrap()))
        );
    }
    let calls: Vec<Value> = lines(&env.agent_log)[before..].to_vec();
    assert_eq!(calls.len(), 2);
    for c in &calls {
        let argv = c["argv"].to_string();
        assert!(
            argv.contains("\"plan\"") || argv.contains("read-only"),
            "only reading: {argv}"
        );
        let told = c["stdin"].as_str().unwrap_or_default();
        let (mine, theirs) = if argv.contains("\"plan\"") {
            ("+one (claude)", "+one (codex)")
        } else {
            ("+one (codex)", "+one (claude)")
        };
        assert!(told.contains(theirs) && !told.contains(mine), "{told}");
        assert!(told.contains("Your own attempt is"), "{told}");
    }
    // A review's task stays with the effort.
    let rtask = reviews[0]["task"].as_str().unwrap().to_string();
    assert!(fails(&env, &["agents", "tasks", "rm", &rtask])
        .await
        .contains("attempt of the effort"));

    // The judge reads the reviews; its letters are the reviews' letters.
    let j = ok(&env, &["effort", "judge", "--judge", "j"]).await;
    assert_eq!(j["labels"], json!(letters));
    let sent =
        String::from_utf8_lossy(&server.received_requests().await.unwrap()[0].body).to_string();
    assert!(sent.contains("<review by="), "{sent}");
    let best = j["best"].as_str().unwrap().to_string();

    // A synthesis starts from the judge's best, by its agent, and gets the
    // others' work, the reviews and the judge's notes.
    let o = lexi_run(&env, &["effort", "synthesize"], &[]).await;
    assert!(o.status.success(), "{}", stderr(&o));
    let e = ok(&env, &["effort", "show"]).await;
    let synth = e["attempts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "synth")
        .cloned()
        .unwrap();
    let best_head = git(&env.repo, &["rev-parse", &format!("lexi/add-a/{best}")]);
    assert_eq!(
        (
            &synth["agent"],
            &synth["from"],
            &synth["branch"],
            &synth["base"],
            &synth["status"]
        ),
        (
            &json!(best),
            &json!(best),
            &json!("lexi/add-a/synth"),
            &json!(best_head),
            &json!("done")
        ),
        "{synth}"
    );
    let told = lines(&env.agent_log).last().unwrap()["stdin"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let start = format!("This branch starts from attempt {}", letter_of(&best));
    for w in [start.as_str(), "<review by=", "<judge>", "> Add a"] {
        assert!(told.contains(w), "{w}: {told}");
    }
    let e2 = fails(&env, &["effort", "synthesize"]).await;
    assert!(e2.contains("has a synthesis already"), "{e2}");
    // It's an attempt like the others: it gets a letter, and can be picked.
    let e = ok(&env, &["effort", "pick", "synth"]).await;
    assert_eq!(e["result"]["branch"], "lexi/add-a/synth");
    assert_eq!(
        e["letters"]["1"].as_object().map(|m| m.len()),
        Some(2),
        "letters come when needed"
    );

    // Or a branch of yours, combined by hand.
    let e2 = fails(&env, &["effort", "pick", "--branch", "lexi/add-a/codex"]).await;
    assert!(e2.contains("one of the effort's own branches"), "{e2}");
    let tree = git(&env.repo, &["rev-parse", "main^{tree}"]);
    let lone = git(&env.repo, &["commit-tree", &tree, "-m", "unrelated"]);
    git(&env.repo, &["branch", "elsewhere", &lone]);
    let e2 = fails(&env, &["effort", "pick", "--branch", "elsewhere"]).await;
    assert!(e2.contains("doesn't carry on from"), "{e2}");
    git(&env.repo, &["branch", "mine", "lexi/add-a/codex"]);
    let e = ok(&env, &["effort", "pick", "--branch", "mine"]).await;
    assert_eq!(
        (&e["result"]["attempt"], &e["result"]["branch"]),
        (&json!("yours"), &json!("mine"))
    );
    let r = ok(&env, &["effort", "ship", "--yes"]).await;
    assert_eq!(r["agent"], "yours");
    let body = lines(&env.gh_log)[0]["body"].as_str().unwrap().to_string();
    assert!(
        body.contains("your branch (picked)") && body.contains("a synthesis by"),
        "{body}"
    );
    let shipped = git(&env.remote, &["log", "-1", "--format=%B", "add-a"]);
    assert!(
        shipped.contains("Co-authored-by: Claude <noreply@anthropic.com>"),
        "the agents' work is in it: {shipped}"
    );

    // Closing never touches your branch; removing forgets the reviews' tasks.
    ok(&env, &["effort", "close"]).await;
    assert_eq!(git(&env.repo, &["branch", "--list", "lexi/*"]), "");
    assert!(
        !git(&env.repo, &["branch", "--list", "mine"]).is_empty(),
        "your branch stays"
    );
    ok(&env, &["effort", "rm", "add-a"]).await;
    let left = ok(&env, &["agents", "tasks", "list"]).await;
    assert_eq!(left, json!([]), "{left}");
}

#[tokio::test]
async fn triage_recommends_a_shape_solo_review_is_reviewed_and_a_budget_stops_it() {
    let env = setup();

    // Nothing named: an agent sizes it first (only reading, a short turn
    // limit, in a worktree at the base), and --yes takes its advice.
    let o = lexi_run(
        &env,
        &[
            "effort",
            "start",
            "Rework the parser BIG\nWRITE a.txt one",
            "--yes",
        ],
        &[],
    )
    .await;
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        stdout(&o).contains("Recommended: compete: claude-code, codex"),
        "{}",
        stdout(&o)
    );
    let e = ok(&env, &["effort", "show"]).await;
    assert_eq!(
        e["triage"]["verdict"]["shape"], "compete",
        "{}",
        e["triage"]
    );
    assert_eq!(e["shape"], "compete");
    assert_eq!(e["attempts"].as_array().unwrap().len(), 2);
    for a in e["attempts"].as_array().unwrap() {
        assert_eq!(a["status"], "done", "{a}");
    }
    let calls = lines(&env.agent_log);
    let t = &calls[0];
    let argv = t["argv"].to_string();
    assert!(
        argv.contains("\"plan\"") && argv.contains("\"--max-turns\",\"20\""),
        "{argv}"
    );
    assert!(t["cwd"].as_str().unwrap().contains("triage"), "{t}");
    assert!(!worktree_dirs(&env)
        .iter()
        .any(|d| d.join("rework-the-parser-big/triage").exists()));
    let ttask = e["triage"]["task"].as_str().unwrap().to_string();
    assert!(fails(&env, &["agents", "tasks", "rm", &ttask])
        .await
        .contains("attempt of the effort"));
    ok(&env, &["effort", "close", "--yes"]).await;

    // No answer (no terminal, no --yes): it waits for its shape.
    let o = lexi_run(
        &env,
        &["effort", "start", "Tweak MEDIUM\nWRITE m.txt x"],
        &[],
    )
    .await;
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(stdout(&o).contains("waits for its shape"), "{}", stdout(&o));
    let e = ok(&env, &["effort", "show"]).await;
    assert_eq!(
        (&e["shape"], &e["attempts"]),
        (&json!("triage"), &json!([]))
    );
    // implement takes the recommendation: solo + review.
    let e = ok(&env, &["effort", "implement"]).await;
    assert_eq!(
        (&e["shape"], &e["reviewer"]),
        (&json!("solo_review"), &json!("codex"))
    );
    assert_eq!(e["attempts"][0]["agent"], "claude-code");

    // The reviewer reads it (only reading); then the agent acts on it.
    let before = lines(&env.agent_log).len();
    let e = ok(&env, &["effort", "review", "--address"]).await;
    let rv = &e["reviews"][0];
    assert_eq!(
        (
            &rv["reviewer"],
            &rv["letter"],
            &rv["status"],
            &rv["addressed"]
        ),
        (&json!("codex"), &Value::Null, &json!("done"), &json!(true)),
        "{rv}"
    );
    let calls = lines(&env.agent_log)[before..].to_vec();
    assert_eq!(calls.len(), 2, "a review, then the attempt's next turn");
    let review_call = calls
        .iter()
        .find(|c| c["argv"].to_string().contains("read-only"))
        .expect("codex reviewed, read-only");
    assert!(review_call["stdin"]
        .as_str()
        .unwrap()
        .contains("+x (claude)"));
    let addressed = calls
        .iter()
        .find(|c| c["argv"].to_string().contains("acceptEdits"))
        .expect("claude-code acted on it");
    assert!(
        addressed["stdin"]
            .as_str()
            .unwrap()
            .contains("Reviews of your work"),
        "{addressed}"
    );
    let plan = ok(&env, &["effort", "ship", "--dry-run"]).await;
    assert!(
        plan["body"].as_str().unwrap().contains("Reviewed by codex"),
        "{plan}"
    );

    // What it's cost (Codex reports nothing), and a budget that stops it.
    let e = ok(&env, &["effort", "budget"]).await;
    assert_eq!(
        e["cost"]["usd"], 0.35,
        "triage 0.10 + turn 0.10 + turn 0.15: {}",
        e["cost"]
    );
    assert_eq!(e["cost"]["unreported"], 1, "{}", e["cost"]);
    ok(&env, &["effort", "budget", "0.30"]).await;
    let err = fails(&env, &["effort", "continue", "More"]).await;
    assert!(err.contains("go over the effort's budget ($0.30)"), "{err}");
    assert!(err.contains("lexi effort budget"), "{err}");
    let e = ok(&env, &["effort", "budget", "none"]).await;
    assert_eq!(e["budget_usd"], Value::Null);

    // Name a shape after a triage-free start.
    let e = ok(&env, &["effort", "start", "Small", "--no-run", "--yes"]).await;
    assert_eq!(e["shape"], "triage");
    let err = fails(&env, &["effort", "implement", "-e", "small"]).await;
    assert!(err.contains("triage the effort first"), "{err}");
    let e = ok(
        &env,
        &["effort", "implement", "-e", "small", "--solo", "codex"],
    )
    .await;
    assert_eq!(
        (&e["shape"], &e["attempts"][0]["agent"]),
        (&json!("solo"), &json!("codex"))
    );
}

#[tokio::test]
async fn a_design_is_discussed_written_approved_and_the_attempts_start_from_it() {
    let env = setup();
    let name = "rework-the-parser-big-design";
    let doc = format!("docs/design/{name}.md");
    let design = format!("lexi/{name}/design");

    // Triage says it needs a design: --yes takes the shape, and the agents
    // discuss it first.
    let o = lexi_run(
        &env,
        &[
            "effort",
            "start",
            "Rework the parser BIG DESIGN\nWRITE a.txt one",
            "--yes",
        ],
        &[],
    )
    .await;
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("It needs a design first"),
        "{}",
        stderr(&o)
    );
    assert!(
        stdout(&o).contains("── claude-code ──") && stdout(&o).contains("── codex ──"),
        "{}",
        stdout(&o)
    );
    assert!(stdout(&o).contains("(not written yet)"), "{}", stdout(&o));
    let e = ok(&env, &["effort", "show"]).await;
    assert_eq!(e["design"]["participants"], json!(["claude-code", "codex"]));
    assert_eq!(e["design"]["editor"], "claude-code");
    for a in e["attempts"].as_array().unwrap() {
        assert_eq!(a["task"], Value::Null, "nothing's implemented yet: {a}");
    }
    let err = fails(&env, &["effort", "implement"]).await;
    assert!(err.contains("design isn't approved yet"), "{err}");
    let err = fails(&env, &["effort", "design", "--approve"]).await;
    assert!(err.contains(&format!("there's no {doc}")), "{err}");

    // Your message: each agent sees it (and the replies before its own),
    // only reading; then the editor writes the doc on the design branch.
    let before = lines(&env.agent_log).len();
    let msg = format!("Two passes, please.\nWRITE {doc} Plan: two passes");
    let e = ok(&env, &["effort", "design", &msg]).await;
    let calls = lines(&env.agent_log)[before..].to_vec();
    assert_eq!(calls.len(), 3, "two replies and an edit");
    let (claude, codex, editor) = (&calls[0], &calls[1], &calls[2]);
    assert!(claude["argv"].to_string().contains("\"plan\""), "{claude}");
    assert!(codex["argv"].to_string().contains("read-only"), "{codex}");
    for c in [claude, codex] {
        assert!(
            c["stdin"].as_str().unwrap().contains("Two passes, please."),
            "{c}"
        );
    }
    assert!(
        codex["stdin"]
            .as_str()
            .unwrap()
            .contains("<message from=\"claude-code\">"),
        "codex sees claude-code's reply: {codex}"
    );
    assert!(
        editor["argv"].to_string().contains("acceptEdits"),
        "{editor}"
    );
    assert_eq!(e["design"]["written"], true, "{}", e["design"]);
    assert_eq!(
        git(&env.repo, &["show", &format!("{design}:{doc}")]),
        "Plan: two passes (claude)"
    );
    assert!(git(&env.repo, &["log", "-1", "--format=%B", &design])
        .contains(&format!("Lexi-Effort: {name}")));
    assert_eq!(
        git(&env.repo, &["status", "--porcelain"]),
        "",
        "your working copy is untouched"
    );
    let o = lexi_run(&env, &["effort", "design", "--show"], &[]).await;
    assert_eq!(stdout(&o).trim(), "Plan: two passes (claude)");
    let kinds: Vec<&str> = e["design"]["thread"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        ["message", "reply", "reply", "edit", "message", "reply", "reply", "edit"]
    );

    // Approve: the attempts start from it.
    let e = ok(&env, &["effort", "design", "--approve"]).await;
    let approved = e["design"]["approved"]["commit"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(approved, git(&env.repo, &["rev-parse", &design]));
    let err = fails(&env, &["effort", "design", "More"]).await;
    assert!(err.contains("approved"), "{err}");
    let before = lines(&env.agent_log).len();
    let e = ok(&env, &["effort", "implement"]).await;
    for a in e["attempts"].as_array().unwrap() {
        assert_eq!(
            (&a["base"], &a["paths"], &a["status"]),
            (&json!(approved), &json!(["a.txt"]), &json!("done")),
            "{a}"
        );
    }
    for c in &lines(&env.agent_log)[before..] {
        assert!(
            c["stdin"]
                .as_str()
                .unwrap()
                .contains(&format!("The approved design for this change is {doc}")),
            "{c}"
        );
    }

    // The pull request carries the doc.
    ok(&env, &["effort", "pick", "claude-code"]).await;
    let r = ok(&env, &["effort", "ship", "--no-pr", "--yes"]).await;
    let mut paths: Vec<String> = r["paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap().to_string())
        .collect();
    paths.sort();
    assert_eq!(paths, ["a.txt".to_string(), doc.clone()]);
    assert_eq!(
        git(&env.remote, &["show", &format!("{name}:{doc}")]),
        "Plan: two passes (claude)"
    );

    // Close and remove: the design branch and its tasks go too.
    ok(&env, &["effort", "close"]).await;
    assert_eq!(git(&env.repo, &["branch", "--list", "lexi/*"]), "");
    ok(&env, &["effort", "rm", name]).await;
    assert_eq!(ok(&env, &["agents", "tasks", "list"]).await, json!([]));
}

/// Worktrees used to be inside `.git`, where Claude Code (and Codex) won't
/// write: there, a write is denied. The next step of such an effort moves
/// its worktree to Lexi's home, and the agent starts a fresh conversation
/// with a recap of the turns so far (its old one may not be found from the
/// new place); then its writes land.
#[tokio::test]
async fn worktrees_inside_git_are_moved_out_and_agents_can_write() {
    let env = setup();
    let o = lexi_run(
        &env,
        &[
            "effort",
            "start",
            "Add notes\nWRITE notes.txt hello",
            "--agent",
            "claude-code",
            "--yes",
        ],
        &[],
    )
    .await;
    assert!(o.status.success(), "{}", stderr(&o));
    let e = ok(&env, &["effort", "show"]).await;
    let a = &e["attempts"][0];
    let task = a["task"].as_str().unwrap().to_string();
    let now = PathBuf::from(a["worktree"].as_str().unwrap());

    // Put it back where an earlier Lexi made it, and see the write denied.
    let old = env.repo.join(".git/lexi/worktrees/add-notes/claude-code");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    git(
        &env.repo,
        &[
            "worktree",
            "move",
            now.to_str().unwrap(),
            old.to_str().unwrap(),
        ],
    );
    let old_s = old.to_string_lossy().to_string();
    let edit = |file: PathBuf, f: &dyn Fn(&mut Value)| {
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        f(&mut v);
        std::fs::write(&file, v.to_string()).unwrap();
    };
    edit(
        env.repo.join(".git/lexi/efforts/add-notes/effort.json"),
        &|v| v["attempts"][0]["worktree"] = json!(old_s),
    );
    edit(
        env.home
            .path()
            .join("agents/tasks")
            .join(&task)
            .join("task.json"),
        &|v| v["folder"]["worktree"] = json!(old_s),
    );
    let out = lexi_run(
        &env,
        &[
            "agents",
            "tasks",
            "continue",
            "--task",
            &task,
            "More\nWRITE more.txt there",
        ],
        &[],
    )
    .await;
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("denied: Write ") && stderr(&out).contains("more.txt"),
        "{}",
        stderr(&out)
    );
    let t = ok(&env, &["agents", "tasks", "show", &task]).await;
    let denied = &t["turns"][1]["denied"];
    assert_eq!(denied[0]["tool_name"], "Write", "{t}");
    assert!(!old.join("more.txt").exists());

    // The effort's next step moves it out; the agent gets a recap, not
    // --resume, and its write lands and is committed.
    let before = lines(&env.agent_log).len();
    ok(&env, &["effort", "continue", "Again\nWRITE more.txt here"]).await;
    let e = ok(&env, &["effort", "show"]).await;
    let a = &e["attempts"][0];
    let wt = PathBuf::from(a["worktree"].as_str().unwrap());
    assert!(!wt.to_string_lossy().contains(".git"), "{}", wt.display());
    assert!(!old.exists(), "the old worktree is gone");
    assert_eq!(
        std::fs::read_to_string(wt.join("more.txt"))
            .unwrap()
            .replace('\r', ""),
        "here (claude)\n"
    );
    assert_eq!(a["commits"], 2, "{a}");
    let call = &lines(&env.agent_log)[before];
    assert!(same_dir(call["cwd"].as_str().unwrap(), &wt), "{call}");
    assert!(!call["argv"].to_string().contains("--resume"), "{call}");
    let stdin = call["stdin"].as_str().unwrap();
    assert!(
        stdin.contains("folder moved") && stdin.contains("Add notes") && stdin.contains("Again"),
        "{stdin}"
    );
    // A recap is given once: the turn after resumes its conversation.
    ok(&env, &["effort", "continue", "Last"]).await;
    let call = lines(&env.agent_log).last().cloned().unwrap();
    assert!(call["argv"].to_string().contains("--resume"), "{call}");
    assert_eq!(git(&env.repo, &["worktree", "prune", "--dry-run"]), "");
}
