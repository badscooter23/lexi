//! Common options (`docs/prompt-design.md` §5): one name per meaning, sent
//! as the field each API calls it — asserted on the bodies three mock APIs
//! (messages, responses, chat-completions) receive for the same prompt.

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

/// A home with `a` (messages), `b` (responses) and `c` (chat-completions),
/// each answering "ok" from the mock server.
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
    (server, home)
}

async fn lexi_run(home: &std::path::Path, args: &[&str]) -> std::process::Output {
    let mut cmd = lexi(home);
    cmd.args(args);
    run(cmd).await
}

async fn last_body(server: &MockServer) -> Value {
    let reqs = server.received_requests().await.unwrap();
    serde_json::from_slice(&reqs.last().unwrap().body).unwrap()
}

async fn send(server: &MockServer, home: &std::path::Path, args: &[&str]) -> Value {
    let o = lexi_run(home, args).await;
    assert!(o.status.success(), "{args:?}: {}", stderr(&o));
    assert_eq!(stdout(&o), "ok\n");
    last_body(server).await
}

#[tokio::test]
async fn one_prompt_option_reaches_each_api_by_its_own_name() {
    let (server, home) = setup().await;
    let h = home.path();
    let o = lexi_run(
        h,
        &[
            "prompts",
            "set",
            "p",
            "tell a joke",
            "-m",
            "2000",
            "-t",
            "0.5",
            "--reasoning",
            "high",
            "--system",
            "Be dry.",
            "--set",
            "by_api.messages.metadata.user_id=team-a",
        ],
    )
    .await;
    assert!(o.status.success(), "{}", stderr(&o));

    let a = send(&server, h, &["respond", "a", "--prompt", "p"]).await;
    assert_eq!(a["max_tokens"], 2000);
    assert_eq!(a["output_config"], json!({ "effort": "high" }));
    assert_eq!(a["system"], "Be dry.");
    assert_eq!(
        a["metadata"]["user_id"], "team-a",
        "by_api.messages applies to messages"
    );
    assert!(
        a.get("temperature").is_none(),
        "messages doesn't carry temperature"
    );

    let b = send(&server, h, &["respond", "b", "--prompt", "p"]).await;
    assert_eq!(b["max_output_tokens"], 2000);
    assert!(b.get("max_tokens").is_none());
    assert_eq!(b["reasoning"], json!({ "effort": "high" }));
    assert_eq!(b["instructions"], "Be dry.");
    assert_eq!(b["temperature"], 0.5);
    assert!(
        b.get("metadata").is_none(),
        "by_api.messages doesn't apply to responses"
    );

    let c = send(&server, h, &["respond", "c", "--prompt", "p"]).await;
    assert_eq!(c["max_tokens"], 2000);
    assert_eq!(c["reasoning_effort"], "high");
    assert_eq!(c["temperature"], 0.5);
    assert_eq!(
        c["messages"],
        json!([
            { "role": "system", "content": "Be dry." },
            { "role": "user", "content": "tell a joke" }
        ])
    );
}

#[tokio::test]
async fn command_options_win_and_ignored_ones_are_said_with_v() {
    let (server, home) = setup().await;
    let h = home.path();
    let o = lexi_run(
        h,
        &[
            "prompts",
            "set",
            "p",
            "hi",
            "-m",
            "2000",
            "--reasoning",
            "high",
        ],
    )
    .await;
    assert!(o.status.success(), "{}", stderr(&o));

    // The command's options win over the prompt's; "none" is each API's word.
    let a = send(
        &server,
        h,
        &[
            "respond",
            "a",
            "--prompt",
            "p",
            "--max-tokens",
            "100",
            "--reasoning",
            "none",
        ],
    )
    .await;
    assert_eq!(a["max_tokens"], 100);
    assert_eq!(a["output_config"]["effort"], "low");
    let b = send(
        &server,
        h,
        &["respond", "b", "--prompt", "p", "--reasoning", "none"],
    )
    .await;
    assert_eq!(b["reasoning"]["effort"], "minimal");
    assert_eq!(b["max_output_tokens"], 2000);

    // An option the API doesn't carry isn't sent; -v says so.
    let o = lexi_run(h, &["respond", "a", "hello", "--seed", "7", "-v"]).await;
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(last_body(&server).await.get("seed").is_none());
    assert!(stderr(&o).contains("not sent: seed"), "{}", stderr(&o));
    // …and without -v nothing is printed about it.
    let o = lexi_run(h, &["respond", "a", "hello", "--seed", "7"]).await;
    assert_eq!(stderr(&o), "");

    // A value out of the API's range is refused for that provider.
    let o = lexi_run(h, &["respond", "b", "hello", "--temperature", "3"]).await;
    assert!(!o.status.success());
    assert!(stderr(&o).contains("temperature 3"), "{}", stderr(&o));
}

#[tokio::test]
async fn an_old_prompt_file_keeps_only_its_text() {
    let (server, home) = setup().await;
    let h = home.path();
    write(
        h,
        "prompts/old.json",
        r#"{"prompt": "old text", "max_tokens": 256, "temperature": 0.7, "role": "system"}"#,
    );
    let a = send(&server, h, &["respond", "a", "--prompt", "old"]).await;
    assert_eq!(a["max_tokens"], 4096, "the API's default, not the old 256");
    assert!(a.get("temperature").is_none());
    assert_eq!(a["messages"][0]["role"], "user");
    assert_eq!(a["messages"][0]["content"][0]["text"], "old text");
    let c = send(&server, h, &["respond", "c", "--prompt", "old"]).await;
    assert!(
        c.get("max_tokens").is_none() && c.get("temperature").is_none(),
        "{c}"
    );
}

#[tokio::test]
async fn options_show_says_what_each_option_is_for_a_provider() {
    let (_server, home) = setup().await;
    let o = lexi_run(home.path(), &["--json", "options", "show", "a"]).await;
    assert!(o.status.success(), "{}", stderr(&o));
    let v: Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v["api"], "messages");
    let by = |n: &str| {
        v["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == n)
            .unwrap()
            .clone()
    };
    assert_eq!(by("max_output_tokens")["sent_as"], "max_tokens");
    assert_eq!(by("max_output_tokens")["default"], 4096);
    assert_eq!(by("temperature")["sent_as"], Value::Null);

    // An API definition alone: its own default, no model limit.
    let o = lexi_run(
        home.path(),
        &["--json", "options", "show", "--api", "responses"],
    )
    .await;
    assert!(o.status.success(), "{}", stderr(&o));
    let v: Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v["api"], "responses");
    let temp = v["options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == "temperature")
        .unwrap();
    assert_eq!(temp["sent_as"], "temperature");
    assert_eq!(temp["maximum"], 2);
    assert!(v.get("provider").is_none());
    // Not both, and not neither.
    let o = lexi_run(home.path(), &["options", "show", "a", "--api", "messages"]).await;
    assert!(!o.status.success());
    let o = lexi_run(home.path(), &["options", "show"]).await;
    assert!(!o.status.success());
    let o = lexi_run(home.path(), &["options", "show", "--api", "nope"]).await;
    assert!(!o.status.success());

    // -t: a table, one column per API that carries an option.
    let o = lexi_run(home.path(), &["options", "list", "-t"]).await;
    assert!(o.status.success(), "{}", stderr(&o));
    let t = stdout(&o);
    assert!(t.starts_with("Common options"), "{t}");
    assert!(
        t.contains("output_config.effort") && t.contains("reasoning_effort"),
        "{t}"
    );
    assert!(
        t.contains("No common options in: embeddings, image-generations"),
        "{t}"
    );

    let o = lexi_run(home.path(), &["--json", "options", "list"]).await;
    let v: Value = serde_json::from_str(&stdout(&o)).unwrap();
    let mot = v
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == "max_output_tokens")
        .unwrap();
    assert_eq!(mot["apis"]["responses"], "max_output_tokens");
    assert_eq!(mot["apis"]["messages"], "max_tokens");
    assert_eq!(mot["apis"]["embeddings"], Value::Null);
}
