//! Port of `packages/gateway/src/tools/sandbox-tools.ts`.
//!
//! Four tools drive the sandbox manager that lives on the TypeScript side; the
//! native adapter has no docker/port-reservation capability, so every tool is a
//! thin pass-through onto `JaitPort<C>` with the original argument shapes:
//!
//! | host method | arguments |
//! |-------------|-----------|
//! | `sandbox.windows.start` | `[{ ramSize?, cpuCores?, diskSize?, version?, rdpPort?, webViewerPort?, sshPort?, waitForWebViewer?, username?, password? }]` → `{ status, … }` |
//! | `sandbox.windows.stop` | `[containerName, { removeStorage? }]` |
//! | `sandbox.linuxDesktop.start` | `[{ projectRoot, screenRes?, mountMode, networkEnabled?, novncPort?, vncPort?, cdpPort?, waitForCdp?, hostGateway? }]` → `{ status, … }` |
//! | `sandbox.linuxDesktop.stop` | `[containerName]` |
//!
//! `projectRoot` comes from the tool context (`ToolContext.projectRoot`).
//! Cancellation mirrors `context.signal.aborted`: the aborted flag is read from
//! `context["aborted"]` or `context["signal"]["aborted"]`.

use super::adapter::{cancelled, error_text, fail, success, validated};
use super::core_jait::JaitPort;
use serde_json::{Map, Value, json};
use std::sync::LazyLock;

static METADATA: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("sandbox-tools-metadata.json"))
        .expect("sandbox-tools-metadata.json")
});

pub fn metadata() -> &'static Value {
    &METADATA
}

pub fn definition(name: &str) -> &'static Value {
    super::adapter::definition(metadata(), name)
}

/// Preserve declaration order and omit absent or null optional fields.
fn forward(request: &mut Map<String, Value>, input: &Value, fields: &[&str]) {
    for &key in fields {
        if let Some(value) = input.get(key).filter(|v| !v.is_null()) {
            let target = if key == "windowsVersion" {
                "version"
            } else {
                key
            };
            request.insert(target.to_owned(), value.clone());
        }
    }
}

fn prepare(name: &str, input: &Value, context: &Value) -> Result<Value, Value> {
    let input = validated(definition(name), input)?;
    if cancelled(context) {
        return Err(fail("Cancelled"));
    }
    Ok(input)
}

pub struct SandboxTools<C> {
    pub host: JaitPort<C>,
}

impl<C: Send + Sync> SandboxTools<C> {
    pub async fn windows_start(&self, input: &Value, context: &Value, host: &C) -> Value {
        let input = match prepare("windows.sandbox.start", input, context) {
            Ok(input) => input,
            Err(error) => return error,
        };
        let mut request = Map::new();
        forward(
            &mut request,
            &input,
            &[
                "ramSize",
                "cpuCores",
                "diskSize",
                "windowsVersion",
                "rdpPort",
                "webViewerPort",
                "sshPort",
                "waitForWebViewer",
                "username",
                "password",
            ],
        );
        match (self.host)("sandbox.windows.start", vec![Value::Object(request)], host).await {
            Ok(Some(result)) => {
                let running = result.get("status").and_then(Value::as_str) == Some("running");
                let message = if running {
                    "Windows sandbox started"
                } else {
                    "Windows sandbox starting (first boot installs Windows; this can take 10-30 minutes)"
                };
                success(message, result)
            }
            Ok(None) => fail("Sandbox manager returned no result"),
            Err(error) => fail(error_text(error)),
        }
    }

    pub async fn windows_stop(&self, input: &Value, context: &Value, host: &C) -> Value {
        let input = match prepare("windows.sandbox.stop", input, context) {
            Ok(input) => input,
            Err(error) => return error,
        };
        let container = input["containerName"].as_str().unwrap_or_default();
        let mut options = Map::new();
        forward(&mut options, &input, &["removeStorage"]);
        match (self.host)(
            "sandbox.windows.stop",
            vec![json!(container), Value::Object(options)],
            host,
        )
        .await
        {
            Ok(_) => success(
                format!("Windows sandbox {container} stopped"),
                json!({ "containerName": container }),
            ),
            Err(error) => fail(error_text(error)),
        }
    }

    pub async fn linux_start(&self, input: &Value, context: &Value, host: &C) -> Value {
        let input = match prepare("linux.desktop.sandbox.start", input, context) {
            Ok(input) => input,
            Err(error) => return error,
        };
        let mut request = Map::new();
        request.insert(
            "projectRoot".to_string(),
            context.get("projectRoot").cloned().unwrap_or(Value::Null),
        );
        forward(&mut request, &input, &["screenRes"]);
        request.insert(
            "mountMode".to_string(),
            input
                .get("mountMode")
                .cloned()
                .unwrap_or_else(|| json!("read-only")),
        );
        forward(
            &mut request,
            &input,
            &[
                "networkEnabled",
                "novncPort",
                "vncPort",
                "cdpPort",
                "waitForCdp",
                "hostGateway",
            ],
        );
        match (self.host)(
            "sandbox.linuxDesktop.start",
            vec![Value::Object(request)],
            host,
        )
        .await
        {
            Ok(Some(result)) => success("Linux desktop sandbox started", result),
            Ok(None) => fail("Sandbox manager returned no result"),
            Err(error) => fail(error_text(error)),
        }
    }

    pub async fn linux_stop(&self, input: &Value, context: &Value, host: &C) -> Value {
        let input = match prepare("linux.desktop.sandbox.stop", input, context) {
            Ok(input) => input,
            Err(error) => return error,
        };
        let container = input["containerName"].as_str().unwrap_or_default();
        match (self.host)("sandbox.linuxDesktop.stop", vec![json!(container)], host).await {
            Ok(_) => success(
                format!("Linux desktop sandbox {container} stopped"),
                json!({ "containerName": container }),
            ),
            Err(error) => fail(error_text(error)),
        }
    }
}
