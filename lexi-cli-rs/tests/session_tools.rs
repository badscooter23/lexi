//! Tools in sessions: web search for the whole session, with a
//! per-participant override; each reply says which tools it was sent with
//! and lists the sources it cited.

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

/// `a` (messages, answered buffered with a citation), `b` (responses,
/// streamed, with a url_citation), `c` (chat-completions: no web search).
async fn setup() -> (MockServer, tempfile::TempDir) {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "model": "claude-x",
            "content": [{ "type": "text", "text": "NVDA rose.", "citations": [
                { "type": "web_search_result_location", "url": "https://news.example/a", "title": "Chips rally" }
            ] }],
            "usage": { "input_tokens": 9, "output_tokens": 3 }
        })))
        .mount(&server)
        .await;
    let completed = json!({ "type": "response.completed", "response": {
        "model": "gpt-x",
        "output": [{ "type": "message", "content": [{ "type": "output_text", "text": "NVDA fell.", "annotations": [
            { "type": "url_citation", "url": "https://news.example/b", "title": "Chips slide" }
        ] }] }],
        "usage": { "input_tokens": 9, "output_tokens": 3 }
    } });
    let sse = format!(
        "event: response.web_search_call.searching\ndata: {{}}\n\n\
         event: response.output_text.delta\ndata: {{\"delta\":\"NVDA fell.\"}}\n\n\
         event: response.completed\ndata: {completed}\n\n"
    );
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(sse),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            "data: {\"choices\":[{\"delta\":{\"content\":\"No idea.\"}}]}\n\ndata: [DONE]\n\n",
        ))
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
             c:\n    url: {url}\n    api: chat-completions\n    api_key: k\n    default_model: llama-x\n"
        ),
    );
    (server, home)
}

async fn ok(home: &std::path::Path, args: &[&str]) -> Value {
    let mut cmd = lexi(home);
    cmd.arg("--json").args(args);
    let o = run(cmd).await;
    assert!(o.status.success(), "{args:?}: {}", stderr(&o));
    serde_json::from_str(stdout(&o).trim()).unwrap()
}

async fn last(server: &MockServer, p: &str) -> Value {
    let reqs = server.received_requests().await.unwrap();
    let r = reqs.iter().rev().find(|r| r.url.path() == p).unwrap();
    serde_json::from_slice(&r.body).unwrap()
}

#[tokio::test]
async fn web_search_for_the_session_with_an_override() {
    let (server, home) = setup().await;
    let h = home.path();
    ok(
        h,
        &[
            "session",
            "new",
            "--with",
            "a",
            "--with",
            "b",
            "--with",
            "c",
            "--tool",
            "web_search",
        ],
    )
    .await;
    let t = ok(h, &["session", "send", "What's moving NVDA today?"]).await;
    let r = t["turn"]["replies"].as_array().unwrap().clone();

    // Anthropic: its web search tool, sent buffered (its stream has no
    // final response to read citations from), with the source listed.
    let a = last(&server, "/messages").await;
    assert_eq!(a["tools"][0]["type"], "web_search_20250305");
    assert!(a.get("stream").is_none(), "{a}");
    assert_eq!(r[0]["tools"], json!(["web_search"]));
    assert_eq!(
        r[0]["sources"],
        json!(["[1] https://news.example/a — Chips rally"])
    );

    // OpenAI: its web search, streamed; the source from the final event.
    let b = last(&server, "/responses").await;
    assert_eq!(b["tools"], json!([{ "type": "web_search" }]));
    assert_eq!(b["stream"], true);
    assert_eq!(
        r[1]["sources"],
        json!(["[1] https://news.example/b — Chips slide"])
    );
    assert!(r[1]["stats"]["first_token_ms"].is_u64());

    // chat-completions has no web search: sent without, and it says so.
    let c = last(&server, "/chat/completions").await;
    assert!(c.get("tools").is_none());
    assert_eq!(r[2]["tools_missing"], json!(["web_search"]));
    assert_eq!(r[2]["text"], "No idea.");

    // Per participant: b searches no more; a follows the session again.
    let s = ok(h, &["session", "edit", "--participant-tools", "b:none"]).await;
    assert_eq!(s["participants"][1]["tools"], json!([]));
    ok(h, &["session", "send", "And now?"]).await;
    assert!(last(&server, "/responses").await.get("tools").is_none());
    assert!(last(&server, "/messages").await.get("tools").is_some());
    let s = ok(
        h,
        &[
            "session",
            "edit",
            "--participant-tools",
            "b:session",
            "--tool",
            "none",
        ],
    )
    .await;
    assert_eq!(s["tools"], json!([]));
    assert!(s["participants"][1]["tools"].is_null());
}
