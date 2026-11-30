//! An in-process host with no folder of its own (the desktop app's CLI tab)
//! sets `Io::out_dir`: `respond --output image` and `generate` save there
//! when not told otherwise, and a relative `--out` is taken from it — never
//! the app process's current folder.

mod common;

use lexi_cli::{execute_line, Io, RunOptions};
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PNG_B64: &str = "iVBORyBmYWtl"; // b"\x89PNG fake"

async fn run(line: &str, out_dir: &std::path::Path) -> (u8, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = {
        let mut io = Io::new(&mut out, &mut err, false);
        io.out_dir = Some(out_dir.to_path_buf());
        let opts = RunOptions {
            color: false,
            allow_shell: false,
        };
        execute_line(line, &mut io, opts).await.code
    };
    let text = String::from_utf8(out).unwrap() + &String::from_utf8(err).unwrap();
    (code, text)
}

// One test: LEXI_HOME is process-wide.
#[tokio::test]
async fn images_go_to_the_hosts_folder() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/images/generations"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{"b64_json": PNG_B64}]
        })))
        .mount(&server)
        .await;
    let home = common::seeded_home();
    std::fs::write(
        home.path().join("providers/providers-config.yaml"),
        format!(
            "providers:\n  openai:\n    template: openai\n    url: {}\n    api_key: k\n",
            server.uri()
        ),
    )
    .unwrap();
    std::env::set_var("LEXI_HOME", home.path());
    std::env::set_var("LEXI_KEY_STORE", "file");
    let images = tempfile::tempdir().unwrap();
    let dir = images.path();

    let (code, text) = run("respond openai fox --output image", dir).await;
    assert_eq!(code, 0, "{text}");
    assert_eq!(
        std::fs::read(dir.join("fox-1.png")).unwrap(),
        b"\x89PNG fake"
    );

    let (code, text) = run("generate openai fox", dir).await;
    assert_eq!(code, 0, "{text}");
    assert!(dir.join("fox-2.png").exists(), "{text}");

    // A relative --out is inside the host's folder; an absolute one is itself.
    let (code, text) = run("respond openai fox --output image --out foxes", dir).await;
    assert_eq!(code, 0, "{text}");
    assert!(dir.join("foxes/fox-1.png").exists(), "{text}");
    let elsewhere = tempfile::tempdir().unwrap();
    let line = format!("generate openai fox --out '{}'", elsewhere.path().display());
    let (code, text) = run(&line, dir).await;
    assert_eq!(code, 0, "{text}");
    assert!(elsewhere.path().join("fox-1.png").exists(), "{text}");
}
