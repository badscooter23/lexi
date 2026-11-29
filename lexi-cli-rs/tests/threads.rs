//! `respond --thread FILE`: a conversation (system prompt, user and assistant
//! turns) sent to each chat API in its own shape — asserted on the bodies
//! three mock APIs (messages, responses, chat-completions) receive.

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

async fn setup() -> (MockServer, tempfile::TempDir) {
    let server = MockServer::start().await;
    for (p, reply) in [
        (
            "/messages",
            json!({ "content": [{ "type": "text", "text": "ok" }] }),
        ),
        (
            "/responses",
            json!({ "output": [{ "type": "message", "content": [{ "type": "output_text", "text": "ok" }] }] }),
        ),
        (
            "/chat/completions",
            json!({ "choices": [{ "message": { "role": "assistant", "content": "ok" } }] }),
        ),
    ] {
        Mock::given(method("POST"))
            .and(path(p))
            .respond_with(ResponseTemplate::new(200).set_body_json(reply))
            .mount(&server)
            .await;
    }
    let home = seeded_home();
    let url = server.uri();
    write(
        home.path(),
        "providers/providers-config.yaml",
        &format!(
            "providers:\n  a:\n    url: {url}\n    api: messages\n    api_key: k\n    default_model: claude-x\n  \
             b:\n    url: {url}\n    api: responses\n    api_key: k\n    default_model: gpt-x\n  \
             c:\n    url: {url}\n    api: chat-completions\n    api_key: k\n    default_model: llama-x\n"
        ),
    );
    write(
        home.path(),
        "thread.yaml",
        "system: Be brief.\nmessages:\n  - role: user\n    content: Hi\n  - role: assistant\n    content: Hello! How can I help?\n",
    );
    (server, home)
}

async fn lexi_run(home: &std::path::Path, args: &[&str]) -> std::process::Output {
    let mut cmd = lexi(home);
    cmd.current_dir(home).args(args);
    run(cmd).await
}

async fn last_body(server: &MockServer) -> Value {
    let reqs = server.received_requests().await.unwrap();
    serde_json::from_slice(&reqs.last().unwrap().body).unwrap()
}

async fn send(server: &MockServer, h: &std::path::Path, p: &str) -> Value {
    let o = lexi_run(
        h,
        &["respond", p, "Name a colour.", "--thread", "thread.yaml"],
    )
    .await;
    assert!(o.status.success(), "{p}: {}", stderr(&o));
    assert_eq!(stdout(&o), "ok\n");
    last_body(server).await
}

#[tokio::test]
async fn a_conversation_goes_to_each_api_in_its_shape() {
    let (server, home) = setup().await;
    let h = home.path();
    let a = send(&server, h, "a").await;
    assert_eq!(a["system"], "Be brief.");
    assert_eq!(
        a["messages"],
        json!([
            { "role": "user", "content": [{ "type": "text", "text": "Hi" }] },
            { "role": "assistant", "content": [{ "type": "text", "text": "Hello! How can I help?" }] },
            { "role": "user", "content": [{ "type": "text", "text": "Name a colour." }] }
        ])
    );

    let b = send(&server, h, "b").await;
    assert_eq!(b["instructions"], "Be brief.");
    assert_eq!(
        b["input"][1],
        json!({ "role": "assistant", "content": [{ "type": "output_text", "text": "Hello! How can I help?" }] })
    );
    assert_eq!(b["input"].as_array().unwrap().len(), 3);

    let c = send(&server, h, "c").await;
    assert_eq!(
        c["messages"],
        json!([
            { "role": "system", "content": "Be brief." },
            { "role": "user", "content": "Hi" },
            { "role": "assistant", "content": "Hello! How can I help?" },
            { "role": "user", "content": "Name a colour." }
        ])
    );
}

#[tokio::test]
async fn system_and_bad_threads() {
    let (server, home) = setup().await;
    let h = home.path();
    // --system is the thread's system prompt when it has none…
    write(
        h,
        "plain.json",
        r#"{"messages": [{"role": "user", "content": "Hi"}]}"#,
    );
    let o = lexi_run(
        h,
        &[
            "respond",
            "a",
            "--thread",
            "plain.json",
            "--system",
            "Be dry.",
        ],
    )
    .await;
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(last_body(&server).await["system"], "Be dry.");
    // …and refused when it has one.
    let o = lexi_run(
        h,
        &[
            "respond",
            "a",
            "Q",
            "--thread",
            "thread.yaml",
            "--system",
            "X",
        ],
    )
    .await;
    assert!(!o.status.success());
    assert!(stderr(&o).contains("system prompt once"), "{}", stderr(&o));
    // A thread that ends with the assistant.
    let o = lexi_run(h, &["respond", "a", "--thread", "thread.yaml"]).await;
    assert!(!o.status.success());
    assert!(
        stderr(&o).contains("ends with a user message"),
        "{}",
        stderr(&o)
    );
    // Not with --prompt.
    let o = lexi_run(
        h,
        &["respond", "a", "--prompt", "x", "--thread", "thread.yaml"],
    )
    .await;
    assert!(
        stderr(&o).contains("--thread or --prompt"),
        "{}",
        stderr(&o)
    );
}
