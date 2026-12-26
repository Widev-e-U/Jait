//! Rune worker protocol. The gateway owns all authority and performs tool calls.
use rune::runtime::{VmResult, budget};
use rune::{Context, Module, Source, Sources, Vm};
use rune_alloc::limit;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{self, BufRead, Read, Write};
use std::sync::{Arc, Mutex};

pub const WORKER_ARG: &str = "--internal-rune-code-mode";
pub const MAX_FRAME: usize = 3 * 1024 * 1024 + 128;
const MAX_OUTPUT: usize = 65_536;
const MEMORY: usize = 16 * 1024 * 1024;
const INSTRUCTIONS: usize = 2_000_000;

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Message {
    Search { query: String, limit: i64 },
    Call { name: String, args: Value },
    Done { value: Option<Value> },
    Error { message: String },
}

/// Start before gateway configuration, with only stdin and stdout as the protocol.
pub fn worker_main() -> io::Result<()> {
    worker(io::BufReader::new(io::stdin()), io::stdout())
}

fn worker(
    mut input: impl BufRead + Send + 'static,
    output: impl Write + Send + 'static,
) -> io::Result<()> {
    let code: String = read_frame(&mut input)?;
    let pipes = Arc::new(Mutex::new((input, output)));
    let result = execute(&code, {
        let pipes = pipes.clone();
        move |request| {
            let mut pipes = pipes
                .lock()
                .map_err(|_| io::Error::other("Code Mode pipes unavailable"))?;
            write_frame(&mut pipes.1, &request)?;
            read_frame(&mut pipes.0)
        }
    });
    let outcome = match result {
        Ok(value) => Message::Done { value },
        Err(message) => Message::Error { message },
    };
    let mut pipes = pipes
        .lock()
        .map_err(|_| io::Error::other("Code Mode pipes unavailable"))?;
    write_frame(&mut pipes.1, &outcome)
}

fn read_frame<T: serde::de::DeserializeOwned>(input: &mut impl BufRead) -> io::Result<T> {
    let mut line = Vec::new();
    input.take(MAX_FRAME as u64).read_until(b'\n', &mut line)?;
    if line.last() != Some(&b'\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Incomplete Code Mode frame",
        ));
    }
    serde_json::from_slice(&line).map_err(io::Error::other)
}

fn write_frame(output: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut *output, value)?;
    output.write_all(b"\n")?;
    output.flush()
}

fn execute(
    code: &str,
    dispatch: impl Fn(Message) -> io::Result<Value> + Send + Sync + 'static,
) -> Result<Option<Value>, String> {
    let result = limit::with(MEMORY, || execute_limited(code, dispatch)).call();
    result.map_err(|error| error.to_string())
}

fn execute_limited(
    code: &str,
    dispatch: impl Fn(Message) -> io::Result<Value> + Send + Sync + 'static,
) -> Result<Option<Value>, Box<dyn std::error::Error>> {
    // Disable stdio and install only these two tool bindings alongside the
    // standard language modules. Rune has no access to the gateway process.
    let mut context = Context::with_config(false)?;
    let mut tools = Module::new();
    let dispatch = Arc::new(dispatch);
    let search = dispatch.clone();
    tools
        .function("search", move |query: rune::alloc::String, limit: i64| {
            exchange(
                &*search,
                Message::Search {
                    query: query.as_str().into(),
                    limit,
                },
            )
        })
        .build()?;
    tools
        .function(
            "call",
            move |name: rune::alloc::String, args: rune::Value| {
                let args = match encode_value(&args, MAX_FRAME) {
                    Ok(args) => args,
                    Err(error) => return VmResult::panic(error.to_string()),
                };
                exchange(
                    &*dispatch,
                    Message::Call {
                        name: name.as_str().into(),
                        args,
                    },
                )
            },
        )
        .build()?;
    context.install(tools)?;
    let mut sources = Sources::new();
    sources.insert(Source::memory(format!("pub fn main() {{\n{code}\n}}"))?)?;
    let mut diagnostics = rune::Diagnostics::new();
    let unit = match rune::prepare(&mut sources)
        .with_context(&context)
        .with_diagnostics(&mut diagnostics)
        .build()
    {
        Ok(unit) => unit,
        Err(_) => {
            let mut output = rune::termcolor::NoColor::new(Vec::new());
            diagnostics.emit(&mut output, &sources)?;
            let bytes = output.into_inner();
            let message = String::from_utf8_lossy(&bytes);
            return Err(format!(
                "Invalid Rune script: {}",
                message.chars().take(2000).collect::<String>()
            )
            .into());
        }
    };
    let mut vm = Vm::new(Arc::new(context.runtime()?), Arc::new(unit));
    let value = budget::with(INSTRUCTIONS, || vm.call(["main"], ())).call()?;
    let value = encode_value(&value, MAX_OUTPUT)?;
    Ok((!value.is_null()).then_some(value))
}

fn exchange(
    dispatch: &impl Fn(Message) -> io::Result<Value>,
    request: Message,
) -> VmResult<rune::Value> {
    match dispatch(request)
        .and_then(|value| serde_json::from_value(value).map_err(io::Error::other))
    {
        Ok(value) => VmResult::Ok(value),
        Err(error) => VmResult::panic(error.to_string()),
    }
}

fn encode_value(value: &rune::Value, maximum: usize) -> io::Result<Value> {
    struct Bounded(Vec<u8>, usize);
    impl Write for Bounded {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            if data.len() > self.1 - self.0.len() {
                return Err(io::Error::other(
                    "Code Mode output too large. Return a smaller summary.",
                ));
            }
            self.0.extend_from_slice(data);
            Ok(data.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut output = Bounded(Vec::new(), maximum);
    serde_json::to_writer(&mut output, value)?;
    serde_json::from_slice(&output.0).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rune_pipes_round_trip_json() {
        let code = r#"
            let hits = search("file.read", 5);
            let result = call(hits[0].name, #{path: "notes"});
            return #{answer: result.data.content, ok: result.ok};
        "#;
        let result = execute(code, |request| match request {
            Message::Search { query, limit } => {
                assert_eq!((query.as_str(), limit), ("file.read", 5));
                Ok(json!([{"name":"file.read"}]))
            }
            Message::Call { name, args } => {
                assert_eq!(name, "file.read");
                assert_eq!(args, json!({"path":"notes"}));
                Ok(json!({"ok":true,"data":{"content":"literal \"quoted\" string"}}))
            }
            other => panic!("unexpected operation: {other:?}"),
        })
        .unwrap();
        assert_eq!(
            result,
            Some(json!({"answer":"literal \"quoted\" string","ok":true}))
        );
    }

    #[test]
    fn rune_rejects_instruction_memory_and_output_overages() {
        for (code, expected) in [
            ("loop {}", "limited"),
            (
                r#"let s = "x"; for n in 0..27 { s = s + s; } return s;"#,
                "alloc",
            ),
            (
                r#"let s = "x"; for n in 0..17 { s = s + s; } return s;"#,
                "output too large",
            ),
        ] {
            let error = execute(code, |_| panic!("unexpected operation")).unwrap_err();
            assert!(error.to_lowercase().contains(expected), "{error}");
        }
    }
}
