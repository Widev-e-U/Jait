//! Provider-only JavaScript. The guest can exchange JSON with the caller but
//! cannot obtain a registry handle or construct an execution context.
mod guest;
use crate::security::consent_executor::ToolResult;
use crate::tools::{
    model_result,
    registry::{SearchOptions, ToolRegistry},
    validate::{ToolInput, validate_tool_input},
};
use serde_json::{Value, json};
use std::{future::Future, pin::Pin, rc::Rc, time::Duration};
use tokio::{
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
const BOOT: &str = r#"
const __requests = [];
let __outcome;
function call(name,args={}) {return new Promise(resolve=>__requests.push({kind:'call',name,args,resolve}))}
function search({query,limit=5}) {return new Promise(resolve=>__requests.push({kind:'search',name:query,args:limit,resolve}))}
const tools = new Proxy(Object.create(null),{get:(_,name)=>args=>call(name,args)});
function __next(){
 if (__outcome && __requests.length) return JSON.stringify({kind:'error',value:'Await all tool calls before returning'});
 return JSON.stringify(__outcome || __requests[0] || {kind:'error',value:'Code left an unresolved promise'});
}
"#;

pub(crate) fn definition() -> Option<Value> {
    guest::AVAILABLE.then(|| json!({"name":NAME,"tier":"core","category":"meta","source":"builtin","risk":"high",
        "description":"Prefer Code Mode for multi-step work or filtering large results. Supply an async JavaScript body. Discover this server's tools with return await search({query:'files'}). Use exact returned names with await tools[name](args) or await call(name,args). Results have ok, message, data. Await each call. Up to 16 operations, no host APIs. Return a concise JSON value to the model. Each tool retains normal approvals. Use direct tools for images and user interaction.",
        "parameters":{"type":"object","properties":{"code":{"type":"string","description":"JavaScript function body with await and return"}},"required":["code"]}}))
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

fn search(catalog: &[Value], query: &str, args: &Value) -> Value {
    let mut registry = ToolRegistry::<()>::new(Rc::new(String::new));
    for tool in catalog {
        registry.register(tool.clone(), Rc::new(|_, _, _| unreachable!("search only")));
    }
    let limit = args.as_i64().unwrap_or(5).clamp(1, 20) as f64;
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
        .filter(|s| !s.trim().is_empty() && s.encode_utf16().count() <= 32768)
    else {
        return ToolResult::message(false, "Supply 1–32768 characters of JavaScript.");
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
    guest::Guest::runtime().await?;
    let mut remaining = Duration::from_secs(3);
    let start = Instant::now();
    let mut vm = timeout(remaining, guest::Guest::new())
        .await
        .map_err(|_| DEADLINE)??;
    remaining = remaining.saturating_sub(start.elapsed());
    let mut source = format!(
        "{BOOT}\n(async()=>{{\n{code}\n}})().then(value=>__outcome={{kind:'done',value}},e=>__outcome={{kind:'error',value:String(e)}})"
    );
    for count in 0..=16 {
        let start = Instant::now();
        let text = timeout(remaining, vm.advance(&source))
            .await
            .map_err(|_| DEADLINE)??;
        remaining = remaining.checked_sub(start.elapsed()).ok_or(DEADLINE)?;
        let mut op: Value =
            serde_json::from_str(&text).map_err(|_| "Invalid Code Mode response")?;
        let kind = match op["kind"].as_str() {
            Some("done") => return Ok(op.get_mut("value").map(Value::take)),
            Some("error") => {
                return Err(op["value"]
                    .as_str()
                    .unwrap_or("JavaScript error")
                    .to_owned());
            }
            Some(k @ ("search" | "call")) => k,
            _ => return Err("Invalid Code Mode operation".into()),
        };
        if count == 16 {
            return Err("Code Mode operation limit reached".into());
        }
        let name = op["name"]
            .as_str()
            .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 512)
            .ok_or("Invalid tool name or query")?;
        let reply = if kind == "search" {
            search(&catalog, name, &op["args"])
        } else {
            let mut matching = catalog.iter().filter(|d| d["name"] == name);
            let Some(tool) = matching.next().filter(|_| matching.next().is_none()) else {
                return Err(format!("Unavailable tool: {name}"));
            };
            let input = validate(tool, &op["args"])?;
            actions.push(name.to_owned());
            let mut result = invoke.invoke(name.to_owned(), input).await?;
            if !result.ok
                && let Some(last) = actions.last_mut()
            {
                last.push_str(" failed");
            }
            result.data = result.data.as_ref().map(model_result::project_model_data);
            serde_json::to_value(result).map_err(|_| "Invalid tool response")?
        };
        let json = reply.to_string();
        if json.encode_utf16().count() > 1024 * 1024 {
            return Err("Tool result too large for Code Mode. Request a smaller page.".into());
        }
        // Encode JSON as a string literal, never as executable source or an object literal.
        source = format!(
            "__requests.shift().resolve(JSON.parse({}))",
            Value::String(json)
        );
    }
    unreachable!()
}

#[cfg(all(test, jait_code_mode))]
mod tests {
    use super::*;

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
        let result=run(&json!({"code":r#"
            const hits = await search({query:'file.read'});
            const r = await tools[hits[0].name]({path:'notes'});
            return [hits.length, r.data.value, r.data.terminalOutputAnsi, typeof process, typeof fetch, typeof require];
        "#}),catalog(),Invoker(&mut calls)).await;
        assert_eq!(calls, 1, "{}", result.message);
        assert_eq!(
            result.data,
            Some(json!([
                1,
                "');throw 1;//",
                null,
                "undefined",
                "undefined",
                "undefined"
            ]))
        );
    }

    #[tokio::test]
    async fn code_mode_rejects_bad_calls_and_stops_unbounded_guest_code() {
        struct Never;
        impl Invoke for Never {
            fn invoke(&mut self, _name: String, _args: Value) -> InvokeFuture<'_> {
                Box::pin(async { panic!("must never dispatch") })
            }
        }
        for code in [
            "return await call('tools.execute',{})",
            "return await call('user.ask')",
            "return await call('browser.handoff')",
            "return await call('file.batch')",
            "return await call('file.write_secret')",
            "return await call('image.view')",
            "return await call('browser.screenshot')",
            "return await call('screenshot.capture')",
            "return await call('missing')",
            "return await call('file.read',{})",
            "return await call('file.read',[])",
            "return new Promise(()=>{})",
            "call('file.read',{path:'unawaited'})",
            "return 'x'.repeat(65537)",
            "while(true){}",
            "while(true) await Promise.resolve()",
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
            &json!({"code":"for(let n=0;n<17;n++)await tools['file.read']({path:'a'})"}),
            catalog(),
            Counting(&mut calls),
        )
        .await;
        assert_eq!(calls, 16, "{}", result.message);
        assert!(!result.ok && result.message.contains("operation limit"));
    }
}
