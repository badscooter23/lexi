//! `session` — chat sessions: each turn goes to every participant; each sees
//! the shared thread (its own reply, or the one chosen with `continue`).

mod common;

use common::{lexi, run, seeded_home, stderr, stdout};
use serde_json::{json, Value};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn write(home: &std::path::Path, rel: &str, text: &str) {
    let p = home.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// `a` (messages) answers "from a", `b` (responses) "from b"; `bad`
/// (chat-completions) fails.
async fn setup() -> (MockServer, tempfile::TempDir) {
    let server = MockServer::start().await;
    // Sessions stream: the mocks answer in each API's SSE events.
    let sse = |body: String| {
        ResponseTemplate::new(200)
            .insert_header("content-type", "text/event-stream")
            .set_body_string(body)
    };
    let ev = |name: &str, data: Value| format!("event: {name}\ndata: {data}\n\n");
    let a_stream = [
        ev("message_start", json!({ "type": "message_start", "message": { "model": "claude-x", "usage": { "input_tokens": 10, "output_tokens": 1 } } })),
        ev("content_block_delta", json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "from a" } })),
        ev("message_delta", json!({ "type": "message_delta", "delta": { "stop_reason": "end_turn" }, "usage": { "output_tokens": 3 } })),
        ev("message_stop", json!({ "type": "message_stop" })),
    ]
    .concat();
    let b_stream = [
        ev("response.output_text.delta", json!({ "type": "response.output_text.delta", "delta": "from b" })),
        ev("response.completed", json!({ "type": "response.completed", "response": {
            "model": "gpt-y",
            "output": [{ "type": "message", "content": [{ "type": "output_text", "text": "from b" }] }],
            "usage": { "input_tokens": 12, "output_tokens": 4 }
        } })),
    ]
    .concat();
    Mock::given(method("POST"))
        .and(path("/messages"))
        .respond_with(sse(a_stream))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(sse(b_stream))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(500).set_body_string("down"))
        .mount(&server)
        .await;
    let home = seeded_home();
    let url = server.uri();
    write(
        home.path(),
        "providers/providers-config.yaml",
        &format!(
            "providers:\n  a:\n    url: {url}\n    api: messages\n    api_key: k\n    default_model: claude-x\n  \
             b:\n    url: {url}\n    api: responses\n    api_key: k\n    default_model: gpt-x\n  \
             bad:\n    url: {url}\n    api: chat-completions\n    api_key: k\n    default_model: llama-x\n"
        ),
    );
    (server, home)
}

async fn lexi_run(home: &std::path::Path, args: &[&str]) -> std::process::Output {
    let mut cmd = lexi(home);
    cmd.args(args);
    run(cmd).await
}

async fn ok(home: &std::path::Path, args: &[&str]) -> Value {
    let mut a = vec!["--json"];
    a.extend_from_slice(args);
    let o = lexi_run(home, &a).await;
    assert!(o.status.success(), "{args:?}: {}", stderr(&o));
    serde_json::from_str(stdout(&o).trim()).unwrap()
}

/// The bodies sent to `p` (a request path), in order.
async fn bodies(server: &MockServer, p: &str) -> Vec<Value> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == p)
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect()
}

#[tokio::test]
async fn a_session_sends_each_turn_to_everyone_with_the_shared_thread() {
    let (server, home) = setup().await;
    let h = home.path();
    let s = ok(
        h,
        &[
            "session",
            "new",
            "--with",
            "a",
            "--with",
            "b:gpt-y",
            "--system",
            "Be brief.",
            "--set",
            "b:temperature=0.2",
        ],
    )
    .await;
    let id = s["id"].as_str().unwrap().to_string();
    assert_eq!(s["participants"][1]["label"], "b · gpt-y");
    assert_eq!(
        s["participants"][1]["settings"],
        json!({ "temperature": 0.2 })
    );

    // Turn 1: both answer, with stats.
    let t = ok(h, &["session", "send", "Hi"]).await;
    let replies = t["turn"]["replies"].as_array().unwrap().clone();
    assert_eq!(replies.len(), 2);
    assert_eq!(replies[0]["text"], "from a");
    assert_eq!(replies[1]["text"], "from b");
    assert_eq!(replies[1]["model"], "gpt-y");
    assert_eq!(replies[0]["stats"]["output_tokens"], 3);
    assert!(replies[0]["stats"]["total_ms"].is_u64());
    let b1 = bodies(&server, "/responses").await;
    assert_eq!(b1[0]["temperature"], 0.2);
    assert_eq!(b1[0]["instructions"], "Be brief.");

    // Turn 2: each sees its own reply to turn 1.
    ok(h, &["session", "send", "--session", &id, "And now?"]).await;
    let a = bodies(&server, "/messages").await;
    assert_eq!(a[1]["system"], "Be brief.");
    assert_eq!(a[1]["messages"][1]["content"][0]["text"], "from a");
    let b = bodies(&server, "/responses").await;
    assert_eq!(b[1]["input"][1]["content"][0]["text"], "from b");

    // Carry b's reply to turn 1: a now sees it.
    ok(h, &["session", "continue", "--turn", "1", "--with", "b"]).await;
    ok(h, &["session", "send", "Third"]).await;
    let a = bodies(&server, "/messages").await;
    assert_eq!(a[2]["messages"][1]["content"][0]["text"], "from b");
    assert_eq!(a[2]["messages"].as_array().unwrap().len(), 5);

    // The session is listed and shown.
    let list = ok(h, &["session", "list"]).await;
    assert_eq!(list[0]["id"], id.as_str());
    assert_eq!(list[0]["title"], "Hi");
    assert_eq!(list[0]["turns"], 3);
    let o = lexi_run(h, &["session", "show"]).await;
    assert!(
        stdout(&o).contains("Turn 1 · you") && stdout(&o).contains("(carried)"),
        "{}",
        stdout(&o)
    );
}

#[tokio::test]
async fn a_failed_reply_is_kept_and_the_others_still_count() {
    let (_server, home) = setup().await;
    let h = home.path();
    ok(h, &["session", "new", "--with", "a", "--with", "bad"]).await;
    let o = lexi_run(h, &["session", "send", "Hi"]).await;
    assert!(o.status.success(), "one reply finished: {}", stderr(&o));
    let out = stdout(&o);
    assert!(out.contains("from a") && out.contains("error:"), "{out}");
    let s = ok(h, &["session", "show"]).await;
    assert_eq!(s["turns"][0]["replies"][1]["status"], "error");

    // Edit: drop the failing one, add b, rename.
    let s = ok(
        h,
        &[
            "session", "edit", "--remove", "bad", "--add", "b", "--title", "Renamed",
        ],
    )
    .await;
    let labels: Vec<&str> = s["participants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["a", "b"]);
    assert_eq!(s["title"], "Renamed");
    // Can't carry a reply that failed.
    let o = lexi_run(h, &["session", "continue", "--turn", "1", "--with", "p2"]).await;
    assert!(!o.status.success());

    // rm
    let id = s["id"].as_str().unwrap().to_string();
    ok(h, &["session", "rm", &id]).await;
    let list = ok(h, &["session", "list"]).await;
    assert_eq!(list, json!([]));
    let o = lexi_run(h, &["session", "send", "Hi"]).await;
    assert!(stderr(&o).contains("no sessions yet"), "{}", stderr(&o));
}

#[tokio::test]
async fn coding_agents_are_gone_from_providers_and_sessions() {
    let (_server, home) = setup().await;
    let h = home.path();
    // A config from when agents were providers: their entries are taken out
    // (with a backup and a notice), the rest stays.
    let cfg = h.join("providers/providers-config.yaml");
    let before = std::fs::read_to_string(&cfg).unwrap();
    std::fs::write(
        &cfg,
        format!("{before}  claude-code:\n    template: claude-code\n  codex:\n    template: codex\n    command: [codex]\n"),
    )
    .unwrap();
    let o = lexi_run(h, &["providers", "list"]).await;
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("Removed the coding-agent providers claude-code, codex"),
        "{}",
        stderr(&o)
    );
    let after = std::fs::read_to_string(&cfg).unwrap();
    assert!(
        !after.contains("claude-code") && !after.contains("codex"),
        "{after}"
    );
    assert!(
        after.contains("  a:") && after.contains("  bad:"),
        "{after}"
    );
    let backups: Vec<_> = std::fs::read_dir(h.join("providers"))
        .unwrap()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("providers-config.yaml.bak-")
        })
        .collect();
    assert_eq!(backups.len(), 1);
    // Once is enough.
    let o = lexi_run(h, &["providers", "list"]).await;
    assert!(
        !stderr(&o).contains("Removed the coding-agent"),
        "{}",
        stderr(&o)
    );

    // A session that had an agent participant still works; the agent's
    // reply says why it didn't run.
    let s = ok(h, &["session", "new", "--with", "a"]).await;
    let id = s["id"].as_str().unwrap();
    let file = h.join("sessions").join(id).join("session.json");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    doc["participants"].as_array_mut().unwrap().push(json!({
        "id": "p2", "provider": "claude-code", "kind": "agent", "label": "claude-code", "settings": {}
    }));
    doc["workspace"] = json!({ "path": "/tmp", "access": "read" });
    std::fs::write(&file, doc.to_string()).unwrap();
    let o = lexi_run(h, &["--json", "session", "send", "Hi"]).await;
    assert!(o.status.success(), "{}", stderr(&o));
    let t: Value = serde_json::from_str(stdout(&o).trim()).unwrap();
    let replies = t["turn"]["replies"].as_array().unwrap();
    assert_eq!(replies[0]["text"], "from a");
    assert_eq!(replies[1]["status"], "error");
    assert!(
        replies[1]["error"]
            .as_str()
            .unwrap()
            .contains("agents no longer take part in chat sessions"),
        "{}",
        replies[1]
    );
}
