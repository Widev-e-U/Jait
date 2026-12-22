//! Provider-only Rune. The guest can exchange JSON with the caller but
//! cannot obtain a registry handle or construct an execution context.
use crate::security::consent_executor::ToolResult;
use crate::text::js_trim;
use crate::tools::{
    model_result,
    registry::{SearchOptions, ToolRegistry},
    validate::{ToolInput, validate_tool_input},
};
use jait_gateway_code_mode as guest;
use serde_json::{Value, json};
use std::{future::Future, pin::Pin, process::Stdio, rc::Rc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::Semaphore,
    time::{Instant, timeout},
};

pub(crate) const NAME: &str = "tools.execute";

pub(crate) type InvokeFuture<'a> =
    Pin<Box<dyn Future<Output = Result<ToolResult, String>> + Send + 'a>>;

/// Supplies nested tool calls to the guest. Keeping the boxed future explicitly
/// `Send` avoids the higher-ranked `AsyncFnMut` bound that leaks a `'static`
/// requirement when the turn future is spawned.
pub(crate) trait Invoke {
    fn invoke(&mut self, name: String, args: Value) -> InvokeFuture<'_>;
}
static SLOTS: Semaphore = Semaphore::const_new(8);
const DEADLINE: &str = "Execution time limit reached";
const WORKER_FAILED: &str = "Rune worker exited or returned an invalid response";

pub(crate) fn definition() -> Value {
    json!({"name":NAME,"tier":"core","category":"meta","source":"builtin","risk":"high",
        "description":"Run a Rune script body (Rust-like syntax) to batch tool calls or filter results. Example: let hits = search(\"files\", 5); return hits; Use call(\"file.read\", #{path: \"README.md\"}) or pass hits[0].name as the tool name. Use #{} for empty arguments and double quotes for strings. Calls are synchronous. Each result has ok, message and optional data. Up to 16 operations. Each tool retains normal approvals. Use direct tools for images and user interaction.",
        "parameters":{"type":"object","properties":{"code":{"type":"string","description":"Rune function body using search(query, limit), call(name, args), and return"}},"required":["code"]}})
}

/// Avoid recursion, nested batches and tools requiring private or interactive UI.
pub(crate) fn candidate(name: &str) -> bool {
    !matches!(
        name,
        NAME | "file.batch"
            | "file.write_secret"
            | "user.ask"
            | "browser.handoff"
            | "image.view"
            | "browser.screenshot"
            | "screenshot.capture"
    )
}

fn search(catalog: &[Value], query: &str, limit: i64) -> Value {
    let mut registry = ToolRegistry::<()>::new(Rc::new(String::new));
    for tool in catalog {
        registry.register(tool.clone(), Rc::new(|_, _, _| unreachable!("search only")));
    }
    let limit = limit.clamp(1, 20) as f64;
    let options = SearchOptions {
        candidates: None,
        disabled_tools: Default::default(),
        limit: Some(limit),
    };
    Value::Array(
        registry
            .search(query, &options)
            .into_iter()
            .map(|t| {
                let d = &t.definition;
                json!({
                    "name": d["name"],
                    "description": d["description"],
                    "parameters": d["parameters"]
                })
            })
            .collect(),
    )
}
fn validate(tool: &Value, args: &Value) -> Result<Value, String> {
    if !args.is_object() {
        return Err("Expected tool arguments object".into());
    }
    let mut input = ToolInput::new(args);
    let validation = validate_tool_input(&tool["parameters"], &mut input)
        .map_err(|_| "Invalid tool arguments".to_string())?;
    if !validation.valid {
        // TS: `throw Error(validation.errors.join("; "))`.
        let errors: Vec<String> = validation
            .errors
            .iter()
            .map(|s| String::from_utf16_lossy(&s.0))
            .collect();
        return Err(if errors.is_empty() {
            "Invalid tool arguments".into()
        } else {
            errors.join("; ")
        });
    }
    Ok(input.value())
}

pub(crate) async fn run(
    input: &Value,
    catalog: Vec<Value>,
    mut invoke: impl Invoke + Send,
) -> ToolResult {
    let Some(code) = input["code"]
        .as_str()
        .filter(|s| !js_trim(s).is_empty() && s.encode_utf16().count() <= 32768)
    else {
        return ToolResult::message(false, "Supply 1–32768 characters of Rune.");
    };
    let Ok(_slot) = SLOTS.try_acquire() else {
        return ToolResult::message(false, "Code Mode is busy.");
    };
    let mut actions = vec![];
    let result = execute(code, catalog, &mut invoke, &mut actions).await;
    let summary = if actions.is_empty() {
        String::new()
    } else {
        format!(" ({})", actions.join(", "))
    };
    match result {
        Ok(data) => ToolResult {
            ok: true,
            message: format!("Code completed{summary}"),
            data,
        },
        Err(reason) => ToolResult::message(false, format!("Code Mode{summary}: {reason}")),
    }
}

async fn execute(
    code: &str,
    mut catalog: Vec<Value>,
    invoke: &mut (dyn Invoke + Send),
    actions: &mut Vec<String>,
) -> Result<Option<Value>, String> {
    catalog.retain(|d| d["name"].as_str().is_some_and(candidate));
    let executable = std::env::current_exe().map_err(|_| WORKER_FAILED)?;
    let mut command = Command::new(executable);
    #[cfg(not(test))]
    command.arg(guest::WORKER_ARG);
    #[cfg(test)]
    command.args([
        "--exact",
        "tools::code_mode::tests::worker_entry",
        "--ignored",
        "--nocapture",
        "--quiet",
    ]);
    let mut child = command
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| WORKER_FAILED)?;
    let mut input = child.stdin.take().ok_or(WORKER_FAILED)?;
    let mut output = BufReader::new(child.stdout.take().ok_or(WORKER_FAILED)?);
    let mut reply = serde_json::to_string(code).map_err(|_| WORKER_FAILED)?;
    let mut remaining = Duration::from_secs(3);
    for count in 0..=16 {
        let start = Instant::now();
        reply.push('\n');
        let operation = timeout(remaining, async {
            input
                .write_all(reply.as_bytes())
                .await
                .map_err(|_| WORKER_FAILED)?;
            let mut bytes = Vec::new();
            loop {
                (&mut output)
                    .take(guest::MAX_FRAME as u64)
                    .read_until(b'\n', &mut bytes)
                    .await
                    .map_err(|_| WORKER_FAILED)?;
                if bytes.last() != Some(&b'\n') {
                    return Err(WORKER_FAILED);
                }
                // Unit tests use the same executable; libtest prints a short preamble.
                #[cfg(test)]
                if bytes == b"\n" || bytes == b"running 1 test\n" {
                    bytes.clear();
                    continue;
                }
                break;
            }
            serde_json::from_slice::<guest::Message>(&bytes).map_err(|_| WORKER_FAILED)
        })
        .await
        .map_err(|_| DEADLINE)??;
        remaining = remaining.checked_sub(start.elapsed()).ok_or(DEADLINE)?;
        let value = match operation {
            guest::Message::Done { value } => return Ok(value),
            guest::Message::Error { message } => return Err(message),
            _ if count == 16 => return Err("Code Mode operation limit reached".into()),
            guest::Message::Search { query, limit } => {
                validate_name(&query)?;
                search(&catalog, &query, limit)
            }
            guest::Message::Call { name, args } => {
                validate_name(&name)?;
                let mut matching = catalog.iter().filter(|d| d["name"] == name);
                let Some(tool) = matching.next().filter(|_| matching.next().is_none()) else {
                    return Err(format!("Unavailable tool: {name}"));
                };
                let input = validate(tool, &args)?;
                actions.push(name.clone());
                let mut result = invoke.invoke(name, input).await?;
                if !result.ok
                    && let Some(last) = actions.last_mut()
                {
                    last.push_str(" failed");
                }
                result.data = result.data.as_ref().map(model_result::project_model_data);
                serde_json::to_value(result).map_err(|_| "Invalid tool response")?
            }
        };
        reply = value.to_string();
        if reply.encode_utf16().count() > 1024 * 1024 {
            return Err("Tool result too large for Code Mode. Request a smaller page.".into());
        }
    }
    unreachable!()
}

fn validate_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty() || name.encode_utf16().count() > 512 {
        return Err("Invalid tool name or query");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "spawned as a Rune worker by Code Mode tests"]
    fn worker_entry() {
        std::process::exit(if guest::worker_main().is_ok() { 0 } else { 1 });
    }

    fn catalog() -> Vec<Value> {
        vec![
            json!({"name":"file.read","description":"Read a project file","parameters":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}}),
            json!({"name":NAME}),
            json!({"name":"user.ask"}),
            json!({"name":"browser.handoff"}),
            json!({"name":"file.batch"}),
            json!({"name":"file.write_secret"}),
            json!({"name":"image.view"}),
            json!({"name":"browser.screenshot"}),
            json!({"name":"screenshot.capture"}),
        ]
    }

    #[test]
    fn code_mode_search_limits_follow_javascript_numbers() {
        let catalog: Vec<Value> = (0..24)
            .map(|index| json!({"name": format!("fixture.tool{index}")}))
            .collect();
        for (limit, expected) in [(1e30, 20), (-1e30, 1), (2.0, 2), (2.5, 5)] {
            let hits = search(&catalog, "fixture", &json!(limit));
            assert_eq!(hits.as_array().unwrap().len(), expected, "limit {limit}");
        }
    }

    #[tokio::test]
    async fn code_mode_sandbox_scopes_search_and_only_passes_json() {
        struct Invoker<'a>(&'a mut usize);
        impl Invoke for Invoker<'_> {
            fn invoke(&mut self, name: String, args: Value) -> InvokeFuture<'_> {
                let calls = &mut *self.0;
                Box::pin(async move {
                    *calls += 1;
                    assert_eq!(name, "file.read");
                    assert_eq!(args, json!({"path":"notes"}));
                    Ok(ToolResult {
                        ok: true,
                        message: "ok".into(),
                        data: Some(json!({"value":"');throw 1;//","terminalOutputAnsi":"hidden"})),
                    })
                })
            }
        }
        let mut calls = 0;
        let result = run(
            &json!({"code":r#"
            let hits = search("file.read", 5);
            let result = call(hits[0].name, #{path: "notes"});
            return [hits.len(), result.data.value];
        "#}),
            catalog(),
            Invoker(&mut calls),
        )
        .await;
        assert_eq!(calls, 1, "{}", result.message);
        assert_eq!(result.data, Some(json!([1, "');throw 1;//"])));
    }

    #[tokio::test]
    async fn code_mode_rejects_bad_calls_and_stops_unbounded_guest_code() {
        struct Never;
        impl Invoke for Never {
            fn invoke(&mut self, _name: String, _args: Value) -> InvokeFuture<'_> {
                Box::pin(async { panic!("must never dispatch") })
            }
        }
        let blank = run(&json!({"code":"\u{feff}\u{a0}"}), catalog(), Never).await;
        assert!(!blank.ok);
        assert_eq!(blank.message, "Supply 1–32768 characters of JavaScript.");

        for code in [
            r#"return call("tools.execute", #{});"#,
            r#"return call("user.ask", #{});"#,
            r#"return call("browser.handoff", #{});"#,
            r#"return call("file.batch", #{});"#,
            r#"return call("file.write_secret", #{});"#,
            r#"return call("image.view", #{});"#,
            r#"return call("browser.screenshot", #{});"#,
            r#"return call("screenshot.capture", #{});"#,
            r#"return call("missing", #{});"#,
            r#"return call("file.read", #{});"#,
            r#"return call("file.read", []);"#,
            r#"return std::fs::read("README.md");"#,
            r#"return std::process::exit(0);"#,
            "loop {}",
        ] {
            let result = run(&json!({"code":code}), catalog(), Never).await;
            assert!(!result.ok, "{code}");
        }
        struct Counting<'a>(&'a mut usize);
        impl Invoke for Counting<'_> {
            fn invoke(&mut self, _name: String, _args: Value) -> InvokeFuture<'_> {
                let calls = &mut *self.0;
                Box::pin(async move {
                    *calls += 1;
                    Ok(ToolResult::message(true, "ok"))
                })
            }
        }
        let mut calls = 0;
        let result = run(
            &json!({"code":r#"for n in 0..17 { call("file.read", #{path: "a"}); }"#}),
            catalog(),
            Counting(&mut calls),
        )
        .await;
        assert_eq!(calls, 16, "{}", result.message);
        assert!(!result.ok && result.message.contains("operation limit"));
    }
}
