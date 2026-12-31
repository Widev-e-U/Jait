//! Exercise the actual Chromium control pipe without a Docker daemon or a user profile.
use super::*;
use axum::{Router, response::Html, routing::get};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::os::unix::fs::symlink;

const PAGE: &str = r#"<!doctype html><title>Call setup</title>
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'">
<label>Agent <input id="agent" oninput="document.querySelector('output').textContent=this.value"></label>
<select id="voice" onchange="document.querySelector('output').textContent=this.value">
<option>Default</option><option value="bright">Bright</option></select>
<button id="save" onclick="document.querySelector('output').textContent='Saved'">Save</button>
<output>Ready</output><div style="height:2000px"></div><footer>End</footer>"#;

struct FixtureAuthority;
impl PreviewBrowserAuthority for FixtureAuthority {
    fn authorize_start(&self) -> BoxFuture<'_, Result<(), HostError>> {
        Box::pin(async { Ok(()) })
    }

    fn authorize_capture(&self) -> BoxFuture<'_, Result<(), HostError>> {
        self.authorize_start()
    }
}

async fn inspect(
    pipe: &mut PreviewCdpPipe,
    origin: &url::Origin,
    selector: &str,
    operation: Value,
) -> Value {
    let action = (!operation.is_null()).then_some(PreviewInteraction {
        operation,
        revoked: ProcessCancellation::default(),
        cancel: ProcessCancellation::default(),
    });
    pipe.inspect(origin, Some(selector), action.as_ref(), &FixtureAuthority)
        .await
        .unwrap()
        .unwrap_or_else(|| panic!("no inspection for {selector}"))
}

#[tokio::test]
#[ignore = "requires installed Chromium, run bun run test:tools:browser"]
async fn native_browser_controls() {
    let fixture = Fixture::new();
    let host = LocalPreviewDockerHost::new(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/preview-chromium.sh"),
        &fixture.0,
        Path::new(SOCKET),
    )
    .unwrap();
    let executable = std::env::var_os("JAIT_TEST_CHROMIUM").expect("missing Chromium path");
    symlink(
        fs::canonicalize(executable).unwrap(),
        host.workdir.0.join("chromium"),
    )
    .unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let first = url::Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let second = first.join("next").unwrap();
    let origin = first.origin();
    let server = tokio::spawn(async move {
        let routes = Router::new().fallback(get(|uri: axum::http::Uri| async move {
            match uri.path() {
                "/" => Html(PAGE),
                "/next" => Html("<title>Next</title>Next"),
                _ => Html(""),
            }
        }));
        axum::serve(listener, routes).await.unwrap();
    });

    let mut pipe = host.start_attached(CONTAINER_ID).unwrap();
    pipe.probe().await.unwrap();
    pipe.navigate(&first, true).await.unwrap();
    let initial = inspect(&mut pipe, &origin, "#save", Value::Null).await;
    assert_eq!(initial["page"]["title"], "Call setup");
    assert_eq!(initial["target"]["name"], "Save");
    assert_eq!(
        inspect(&mut pipe, &origin, "#missing", Value::Null).await["target"]["found"],
        false
    );

    for (selector, kind, value) in [("#agent", "fill", "Riley"), ("#voice", "select", "bright")] {
        let result = inspect(
            &mut pipe,
            &origin,
            selector,
            json!({"kind":kind,"value":value}),
        )
        .await;
        assert!(result["page"]["text"].as_str().unwrap().contains(value));
    }

    let review = inspect(
        &mut pipe,
        &origin,
        "#save",
        json!({"kind":"reviewClick","ticket":"save"}),
    )
    .await;
    let clicked = inspect(
        &mut pipe,
        &origin,
        "#save",
        json!({
            "kind":"click","ticket":"save","review":review["page"]["clickReview"]
        }),
    )
    .await;
    assert!(clicked["page"]["text"].as_str().unwrap().contains("Saved"));
    assert_eq!(
        inspect(&mut pipe, &origin, "footer", Value::Null).await["target"]["offscreen"],
        true
    );
    let scrolled = inspect(
        &mut pipe,
        &origin,
        "footer",
        json!({"kind":"scroll","x":0,"y":5000}),
    )
    .await;
    assert_eq!(scrolled["target"]["offscreen"], false);

    let viewport = pipe.screenshot(&origin).await.unwrap().unwrap();
    let full = pipe.screenshot_full_page(&origin).await.unwrap().unwrap();
    let height = |png| {
        image::load_from_memory(&STANDARD.decode(png).unwrap())
            .unwrap()
            .height()
    };
    assert!(height(full) > height(viewport));
    let wrong = url::Url::parse("http://127.0.0.1:1/").unwrap().origin();
    assert!(pipe.screenshot(&wrong).await.unwrap().is_none());

    pipe.navigate(&second, true).await.unwrap();
    for (direction, expected) in [
        (HistoryDirection::Back, first),
        (HistoryDirection::Forward, second),
    ] {
        pipe.history(
            direction,
            &origin,
            &FixtureAuthority,
            &ProcessCancellation::default(),
        )
        .await
        .unwrap();
        assert_eq!(
            pipe.read_page_metrics().await.unwrap().unwrap().url,
            expected.as_str()
        );
    }
    let _ = pipe
        .request(json!({"method": "Browser.close", "params": {}}))
        .await;
    if timeout(Duration::from_secs(5), host.drain()).await.is_err() {
        drop(pipe);
        timeout(Duration::from_secs(5), host.drain()).await.unwrap();
    } else {
        drop(pipe);
    }
    server.abort();
}
