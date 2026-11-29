//! Sessions with image replies (an image model as a participant, its image
//! carried to the next turn, judged with the images) and the near-the-limit
//! tools: `session usage`, `compress`, `prune` and `new --from`.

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

/// An Anthropic-style stream that writes `text` (5 input tokens).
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

/// `a` and `b` answer (Messages API), `j` judges (best: A), `s` writes
/// summaries and syntheses, `img` makes images (OpenAI's Images API).
async fn setup() -> (MockServer, tempfile::TempDir) {
    let server = MockServer::start().await;
    let verdict = r#"{"ranking": ["A", "B"], "best": "A", "reasons": {"A": "right", "B": "thin"}, "scores": {"A": 9, "B": 5}}"#;
    for (p, text) in [
        ("/a/messages", "from a"),
        ("/b/messages", "from b"),
        ("/j/messages", verdict),
        ("/s/messages", "The user likes foxes."),
    ] {
        Mock::given(method("POST"))
            .and(path(p))
            .respond_with(messages_sse(text))
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/img/images/generations"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{ "b64_json": "iVBORw0KGgo=", "revised_prompt": "a calm fox" }]
        })))
        .mount(&server)
        .await;
    let home = seeded_home();
    let url = server.uri();
    let mut cfg = String::from("providers:\n");
    for name in ["a", "b", "j", "s"] {
        cfg.push_str(&format!(
            "  {name}:\n    url: {url}/{name}\n    api: messages\n    api_key: k\n    default_model: {name}-model\n"
        ));
    }
    cfg.push_str(&format!(
        "  img:\n    url: {url}/img\n    api: image-generations\n    api_key: k\n    default_model: img-model\n"
    ));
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

/// The text of a Messages API message's content blocks.
fn texts(m: &Value) -> String {
    m["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| b["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn an_image_models_reply_is_saved_carried_and_judged() {
    let (server, home) = setup().await;
    let h = home.path();
    ok(
        h,
        &[
            "session", "new", "--with", "a", "--with", "img", "--judge", "j",
        ],
    )
    .await;
    let t = ok(h, &["session", "send", "Draw a fox"]).await;
    let img = &t["turn"]["replies"][1];
    assert_eq!(img["status"], "done", "{img}");
    let a = &img["artifacts"][0];
    assert_eq!(a["type"], "image");
    assert_eq!(a["revised_prompt"], "a calm fox");
    // Saved in the session's folder.
    let file = a["path"].as_str().unwrap();
    assert!(
        std::path::Path::new(file)
            .components()
            .any(|c| c.as_os_str() == "sessions"),
        "{file}"
    );
    assert!(std::path::Path::new(file).is_file());
    // The image API got the message alone, without a warning about it.
    let ib = bodies(&server, "/img/images/generations").await;
    assert_eq!(ib[0]["prompt"], "Draw a fox");
    assert!(img["warnings"].is_null(), "{img}");

    // The judge sees the image (Messages takes images: in:image).
    let j = ok(h, &["session", "judge"]).await;
    assert_eq!(j["status"], "done", "{j}");
    let jb = bodies(&server, "/j/messages").await;
    let blocks = jb[0]["messages"][0]["content"].as_array().unwrap();
    assert!(
        blocks.iter().any(|b| b["type"] == "image"),
        "{}",
        jb[0]["messages"][0]
    );

    // Carried into the next turn: `a` gets the image at the start of the
    // next message and a note in the reply; the image API, the message.
    ok(h, &["session", "continue", "--turn", "1", "--with", "p2"]).await;
    ok(h, &["session", "send", "Make it blue"]).await;
    let ab = bodies(&server, "/a/messages").await;
    let m = ab[1]["messages"].as_array().unwrap();
    assert_eq!(m.len(), 3, "{}", ab[1]);
    assert_eq!(
        texts(&m[1]),
        "[image: a calm fox] (attached to the next message)"
    );
    assert_eq!(m[2]["content"][0]["type"], "image");
    assert_eq!(m[2]["content"][0]["source"]["data"], "iVBORw0KGgo=");
    assert_eq!(texts(&m[2]), "Make it blue");
    let ib = bodies(&server, "/img/images/generations").await;
    assert_eq!(ib[1]["prompt"], "Make it blue");
}

#[tokio::test]
async fn usage_compress_prune_and_a_new_session_from_a_summary() {
    let (server, home) = setup().await;
    let h = home.path();
    // `a`'s model has a tiny window; `b`'s isn't known.
    write(
        h,
        "providers/a/configured-models.yaml",
        "models:\n  a-model:\n    name: A\n    limits:\n      context_window: 8\n",
    );
    let s = ok(
        h,
        &[
            "session",
            "new",
            "--with",
            "a",
            "--with",
            "b",
            "--synthesizer",
            "s",
        ],
    )
    .await;
    let id = s["id"].as_str().unwrap().to_string();
    for m in ["One", "Two", "Three"] {
        ok(h, &["session", "send", m]).await;
    }
    let u = ok(h, &["session", "usage"]).await;
    assert_eq!(u["near"], true, "{u}");
    assert_eq!(u["worst"]["participant"], "p1");
    assert_eq!(u["worst"]["window"], 8);
    assert_eq!(u["participants"][0]["from"], "reported");
    assert_eq!(u["unknown"], json!(["b"]), "{u}");
    // Sending warns.
    let o = lexi_run(h, &["session", "send", "Four"]).await;
    assert!(o.status.success());
    assert!(stderr(&o).contains("near a"), "{}", stderr(&o));
    assert!(stderr(&o).contains("lexi session compress"));

    // Compress turns 1–3: the summary leads turn 4's message.
    let c = ok(h, &["session", "compress", "--turns", "3"]).await;
    assert_eq!(c["summary"]["through"], 3);
    assert_eq!(c["summary"]["text"], "The user likes foxes.");
    let sb = bodies(&server, "/s/messages").await;
    let input = texts(&sb[0]["messages"][0]);
    assert!(
        input.contains("User: One") && input.contains("User: Three"),
        "{input}"
    );
    assert!(!input.contains("User: Four"), "{input}");
    // Right after it, the last reported count is stale: an estimate.
    let u = ok(h, &["session", "usage"]).await;
    assert_eq!(u["participants"][0]["from"], "estimate", "{u}");
    ok(h, &["session", "send", "Five"]).await;
    let ab = bodies(&server, "/a/messages").await;
    let m = ab.last().unwrap()["messages"].as_array().unwrap().clone();
    assert_eq!(m.len(), 3, "{m:?}");
    assert!(texts(&m[0]).contains("The user likes foxes."));
    assert!(texts(&m[0]).contains("Four"));
    // After a turn, reported again.
    let u = ok(h, &["session", "usage"]).await;
    assert_eq!(u["participants"][0]["from"], "reported");

    // `show` marks them.
    let o = lexi_run(h, &["session", "show"]).await;
    let out = stdout(&o);
    assert!(out.contains("Turn 1 · you  (summarized)"), "{out}");
    assert!(out.contains("Summary · a summary of turns 1–3"), "{out}");

    // Prune through turn 4: the summary and turns 1–4 aren't sent.
    let p = ok(h, &["session", "prune", "--turns", "4"]).await;
    assert_eq!(p["pruned"], 4);
    ok(h, &["session", "send", "Six"]).await;
    let ab = bodies(&server, "/a/messages").await;
    let m = ab.last().unwrap()["messages"].as_array().unwrap().clone();
    assert_eq!(m.len(), 3, "turn 5 and the new message: {m:?}");
    assert_eq!(texts(&m[0]), "Five");
    assert!(!texts(&m[0]).contains("foxes"));
    // Undo both.
    ok(h, &["session", "prune", "--turns", "0"]).await;
    let cl = ok(h, &["session", "compress", "--clear"]).await;
    assert!(cl["summary"].is_null() && cl["pruned"].is_null(), "{cl}");

    // A new session from a summary of this one.
    let n = ok(h, &["session", "new", "--from", &id]).await;
    assert_ne!(n["id"], id);
    assert_eq!(n["summary"]["through"], 0);
    assert_eq!(n["summary"]["from"], id);
    assert_eq!(n["participants"].as_array().unwrap().len(), 2);
    assert_eq!(n["synthesizer"]["provider"], "s");
    // (Named: two sessions updated in the same second sort either way.)
    let nid = n["id"].as_str().unwrap().to_string();
    ok(h, &["session", "send", "-s", &nid, "Hello again"]).await;
    let ab = bodies(&server, "/a/messages").await;
    let m = ab.last().unwrap()["messages"].as_array().unwrap().clone();
    assert_eq!(m.len(), 1);
    assert!(texts(&m[0]).contains("The user likes foxes."));
    assert!(texts(&m[0]).contains("Hello again"));

    // Compressing what's already summarized is refused.
    let o = lexi_run(h, &["session", "compress", "--turns", "0"]).await;
    assert!(!o.status.success());
}
