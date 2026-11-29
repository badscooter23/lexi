//! `session judge` / `synthesize` and the auto switches: a judge ranks a
//! turn's replies (blind, shuffled labels), a synthesizer writes one answer,
//! and the conversation carries the synthesis, else the judge's pick.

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

/// `a` and `b` answer; `j` judges (best: A); `bad` judges with nonsense;
/// `s` synthesizes. Each is a Messages API at its own path.
async fn setup() -> (MockServer, tempfile::TempDir) {
    let server = MockServer::start().await;
    let verdict = r#"{"ranking": ["A", "B"], "best": "A", "reasons": {"A": "right", "B": "thin"}, "scores": {"A": 9, "B": 5}}"#;
    for (p, text) in [
        ("/a/messages", "from a"),
        ("/b/messages", "from b"),
        ("/j/messages", verdict),
        ("/bad/messages", "I like both."),
        ("/s/messages", "combined"),
    ] {
        Mock::given(method("POST"))
            .and(path(p))
            .respond_with(messages_sse(text))
            .mount(&server)
            .await;
    }
    let home = seeded_home();
    let url = server.uri();
    let mut cfg = String::from("providers:\n");
    for name in ["a", "b", "j", "bad", "s"] {
        cfg.push_str(&format!(
            "  {name}:\n    url: {url}/{name}\n    api: messages\n    api_key: k\n    default_model: {name}-model\n"
        ));
    }
    write(home.path(), "providers/providers-config.yaml", &cfg);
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
async fn auto_judging_and_synthesis_after_each_turn() {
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
            "--judge",
            "j",
            "--synthesizer",
            "s",
            "--auto-judge",
            "--auto-synthesize",
        ],
    )
    .await;
    let t = ok(h, &["session", "send", "Hi"]).await;
    let turn = &t["turn"];
    let j = &turn["judgement"];
    assert_eq!(j["status"], "done", "{j}");
    // "A" is whichever reply got that label; the judge said A is best.
    assert_eq!(j["best"], j["labels"]["A"]);
    assert_eq!(j["scores"][j["best"].as_str().unwrap()], 9);
    assert_eq!(turn["synthesis"]["text"], "combined");
    assert_eq!(turn["synthesis"]["participant"], "synthesis");

    // The judge saw both answers under labels, and its instructions.
    let jb = bodies(&server, "/j/messages").await;
    assert!(jb[0]["system"]
        .as_str()
        .unwrap()
        .contains("You are judging"));
    let input = jb[0]["messages"][0]["content"][0]["text"].as_str().unwrap();
    assert!(
        input.contains("<answer label=\"A\">") && input.contains("<answer label=\"B\">"),
        "{input}"
    );
    assert!(input.contains("from a") && input.contains("from b"));
    assert!(
        !input.contains("a-model") && !input.contains("p1"),
        "the judge doesn't see who wrote what"
    );
    // The synthesizer got the judge's notes.
    let sb = bodies(&server, "/s/messages").await;
    assert!(sb[0]["messages"][0]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("<judgement>"));

    // The synthesis is what everyone sees next.
    ok(h, &["session", "send", "Next"]).await;
    let ab = bodies(&server, "/a/messages").await;
    assert_eq!(ab[1]["messages"][1]["content"][0]["text"], "combined");
}

#[tokio::test]
async fn judging_on_request_and_keeping_only_the_winner() {
    let (server, home) = setup().await;
    let h = home.path();
    // No judge yet.
    ok(
        h,
        &[
            "session", "new", "--with", "a", "--with", "b", "--keep", "carried",
        ],
    )
    .await;
    ok(h, &["session", "send", "Hi"]).await;
    let o = lexi_run(h, &["session", "judge"]).await;
    assert!(!o.status.success());
    assert!(stderr(&o).contains("pick a judge first"), "{}", stderr(&o));

    // A judge that doesn't answer in JSON: the turn says so.
    ok(h, &["session", "edit", "--judge", "bad"]).await;
    let o = lexi_run(h, &["--json", "session", "judge"]).await;
    assert!(!o.status.success());
    let j: Value = serde_json::from_str(stdout(&o).trim()).unwrap();
    assert_eq!(j["status"], "error");
    assert_eq!(j["text"], "I like both.");

    // A real verdict: the loser's text is dropped (keep: carried), its stats stay.
    ok(h, &["session", "edit", "--judge", "j"]).await;
    let j = ok(h, &["session", "judge", "--turn", "1"]).await;
    let best = j["best"].as_str().unwrap().to_string();
    let s = ok(h, &["session", "show"]).await;
    for r in s["turns"][0]["replies"].as_array().unwrap() {
        if r["participant"] == best.as_str() {
            assert!(r["text"].is_string());
        } else {
            assert_eq!(r["dropped"], true, "{r}");
            assert!(r.get("text").is_none() && r["stats"]["total_ms"].is_u64());
        }
    }
    // The judge's pick is what everyone sees next.
    ok(h, &["session", "send", "Next"]).await;
    let ab = bodies(&server, "/a/messages").await;
    let carried = ab.last().unwrap()["messages"][1]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    let winner_text = if best == "p1" { "from a" } else { "from b" };
    assert_eq!(carried, winner_text);

    // Synthesize on request (the judge synthesizes when there's no synthesizer)…
    // …needs two finished replies: turn 1 kept only one.
    let o = lexi_run(h, &["session", "synthesize", "--turn", "1"]).await;
    assert!(stderr(&o).contains("at least two"), "{}", stderr(&o));
    let syn = ok(h, &["session", "synthesize", "--turn", "2"]).await;
    assert_eq!(syn["status"], "done");
    // Carry the synthesis by name.
    ok(
        h,
        &["session", "continue", "--turn", "2", "--with", "synthesis"],
    )
    .await;
}
