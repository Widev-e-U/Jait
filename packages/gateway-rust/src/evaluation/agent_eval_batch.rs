//! Offline evaluation of captured Jait event streams. Reports and exports contain
//! only fixed event categories and result codes. Replay never executes tools.
use super::agent_eval::EventParser;
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

const MAX_BATCH_BYTES: u64 = 4 * 1024 * 1024;
const MAX_RUNS: usize = 256;
const MAX_EVENTS_PER_RUN: usize = 10_000;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Batch {
    version: u8,
    runs: Vec<Fixture>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Fixture {
    chunks: Vec<String>,
    expected: Outcome,
    max_tool_calls: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Completed,
    ProviderError,
    RequiresInput,
    ToolLimit,
    EventLimit,
    Malformed,
    Interrupted,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum EventKind {
    Response,
    Reasoning,
    ToolCall,
    ToolResult,
    InputRequired,
    Error,
    Done,
    Other,
}

impl EventKind {
    fn from_stream(kind: &str) -> Self {
        match kind {
            "token" | "content_rollback" => Self::Response,
            "thinking" => Self::Reasoning,
            "tool_start" => Self::ToolCall,
            "tool_result" | "tool_output" => Self::ToolResult,
            "approval_required" | "user_question" => Self::InputRequired,
            "error" => Self::Error,
            "done" => Self::Done,
            _ => Self::Other,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RunResult {
    run_id: String,
    expected: Outcome,
    outcome: Outcome,
    matched: bool,
    tool_calls: usize,
    event_count: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Trajectory<'a> {
    version: u8,
    #[serde(flatten)]
    run: &'a RunResult,
    events: &'a [EventKind],
}

#[derive(Serialize)]
struct Report<'a> {
    version: u8,
    matched: bool,
    runs: &'a [RunResult],
}

fn replay(fixture: &Fixture, output: &mut Vec<EventKind>, calls: &mut usize) -> Outcome {
    let mut parser = EventParser::default();
    // Include a final empty chunk so a final data line without a newline is
    // interpreted even when the stream has been read in pieces.
    let chunks = fixture
        .chunks
        .iter()
        .flat_map(|chunk| chunk.split_inclusive('\n'));
    for (chunk, final_chunk) in chunks.map(|chunk| (chunk, false)).chain([("", true)]) {
        let Ok(events) = parser.push(chunk, final_chunk) else {
            return Outcome::Malformed;
        };
        for event in events {
            if output.len() == MAX_EVENTS_PER_RUN {
                return Outcome::EventLimit;
            }
            let kind = EventKind::from_stream(event["type"].as_str().expect("validated event"));
            output.push(kind);
            match kind {
                EventKind::Done => return Outcome::Completed,
                EventKind::Error => return Outcome::ProviderError,
                EventKind::InputRequired => return Outcome::RequiresInput,
                EventKind::ToolCall => {
                    *calls += 1;
                    if *calls > fixture.max_tool_calls.unwrap_or(50) {
                        return Outcome::ToolLimit;
                    }
                }
                _ => {}
            }
        }
    }
    Outcome::Interrupted
}

/// Returns whether every replay matched its expected outcome. An invalid batch
/// or write failure is an error. Diagnostics never quote captured input fields.
pub fn run_batch(input: impl Read, mut output: impl Write, trajectory: bool) -> io::Result<bool> {
    let mut raw = Vec::new();
    input.take(MAX_BATCH_BYTES + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_BATCH_BYTES {
        return Err(io::Error::other("Replay batch exceeds 4 MiB"));
    }
    let batch: Batch = serde_json::from_slice(&raw).map_err(|error| {
        io::Error::other(format!("Invalid replay batch on line {}", error.line()))
    })?;
    if batch.version != 1 || batch.runs.is_empty() || batch.runs.len() > MAX_RUNS {
        return Err(io::Error::other(
            "Replay batch requires version 1 and 1 to 256 runs",
        ));
    }
    let mut runs = Vec::with_capacity(batch.runs.len());
    let mut events_by_run = Vec::with_capacity(batch.runs.len());
    for (index, fixture) in batch.runs.iter().enumerate() {
        let mut events = Vec::new();
        let mut tool_calls = 0;
        let outcome = replay(fixture, &mut events, &mut tool_calls);
        runs.push(RunResult {
            run_id: format!("fixture-{:04}", index + 1),
            expected: fixture.expected,
            outcome,
            matched: outcome == fixture.expected,
            tool_calls,
            event_count: events.len(),
        });
        if trajectory {
            events_by_run.push(events);
        }
    }
    let matched = runs.iter().all(|run| run.matched);
    if trajectory {
        for (run, events) in runs.iter().zip(&events_by_run) {
            serde_json::to_writer(
                &mut output,
                &Trajectory {
                    version: 1,
                    run,
                    events,
                },
            )?;
            output.write_all(b"\n")?;
        }
    } else {
        serde_json::to_writer_pretty(
            &mut output,
            &Report {
                version: 1,
                matched,
                runs: &runs,
            },
        )?;
        output.write_all(b"\n")?;
    }
    Ok(matched)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn stable_order_recovery_and_payload_free_exports() {
        let secret = "private-api-key-and-local-path";
        let input = json!({"version":1,"runs":[
            {"expected":"interrupted","chunks":[format!("data: {{\"type\":\"token\",\"content\":\"{secret}\"}}\n")]},
            {"expected":"completed","chunks":["data: {\"type\":\"tool_",format!("start\",\"args\":\"{secret}\"}}\ndata: {{\"type\":\"{secret}\"}}\ndata: {{\"type\":\"done\"}}"),"\n"]},
            {"expected":"malformed","chunks":[format!("data: invalid {secret}")]},
            {"expected":"provider_error","chunks":[format!("data: {{\"type\":\"error\",\"message\":\"{secret}\"}}\n")]}
        ]}).to_string();
        let mut first = Vec::new();
        let mut second = Vec::new();
        assert!(run_batch(input.as_bytes(), &mut first, true).unwrap());
        assert!(run_batch(input.as_bytes(), &mut second, true).unwrap());
        assert_eq!(first, second);
        let export = String::from_utf8(first).unwrap();
        assert!(!export.contains(secret));
        let rows: Vec<Value> = export
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows[0]["runId"], "fixture-0001");
        assert_eq!(rows[0]["events"], json!(["response"]));
        assert_eq!(rows[1]["events"], json!(["tool_call", "other", "done"]));
        assert_eq!(rows[1]["toolCalls"], 1);
        assert_eq!(rows[2]["events"], json!([]));
        assert_eq!(rows[3]["events"], json!(["error"]));
        let mut report = Vec::new();
        assert!(run_batch(input.as_bytes(), &mut report, false).unwrap());
        let report: Value = serde_json::from_slice(&report).unwrap();
        assert!(report["runs"][0].get("events").is_none());
    }

    #[test]
    fn completed_results_are_independent_of_chunk_boundaries() {
        let trailer = "data: invalid";
        let only_done = "data: {\"type\":\"done\"}\n";
        for chunks in [
            vec![only_done.to_owned() + trailer],
            vec![only_done.into(), trailer.into()],
        ] {
            let fixture = Fixture {
                chunks,
                expected: Outcome::Completed,
                max_tool_calls: None,
            };
            assert!(replay(&fixture, &mut Vec::new(), &mut 0) == Outcome::Completed);
        }
    }

    #[test]
    fn outcomes_fail_a_mismatched_batch_without_stopping_later_runs() {
        let input = br#"{"version":1,"runs":[
            {"expected":"completed","chunks":["data: {\"type\":\"approval_required\"}"]},
            {"expected":"tool_limit","maxToolCalls":0,"chunks":["data: {\"type\":\"tool_start\"}"]}
        ]}"#;
        let mut report = Vec::new();
        assert!(!run_batch(input.as_slice(), &mut report, false).unwrap());
        let report: Value = serde_json::from_slice(&report).unwrap();
        assert_eq!(report["runs"][0]["outcome"], "requires_input");
        assert_eq!(report["runs"][1]["outcome"], "tool_limit");
    }
}
