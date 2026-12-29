//! Compare checkout timing summaries without a browser or external services.

use std::collections::BTreeMap;

use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Operation {
    step: &'static str,
    tool: &'static str,
}

struct Run<'a> {
    total_ms: f64,
    steps: &'a [(Operation, f64)],
}

fn percentile(samples: &[f64], percent: f64) -> f64 {
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = (percent / 100.0 * sorted.len() as f64).ceil() as usize;
    sorted[rank - 1]
}

fn rounded(ms: f64) -> f64 {
    (ms * 10.0).round() / 10.0
}

fn summarize(journey: &[Operation], runs: &[Run<'_>]) -> Result<Value, &'static str> {
    if journey.is_empty() || runs.is_empty() {
        return Err("benchmark requires a journey and samples");
    }
    let valid_duration = |value: f64| value.is_finite() && value >= 0.0;
    for run in runs {
        if run.steps.iter().map(|(op, _)| op).ne(journey) {
            return Err("sample differs from the planned journey");
        }
        if !valid_duration(run.total_ms) || run.steps.iter().any(|(_, ms)| !valid_duration(*ms)) {
            return Err("sample has an invalid duration");
        }
    }

    let totals: Vec<_> = runs.iter().map(|run| run.total_ms).collect();
    let mut by_tool: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for run in runs {
        for (op, ms) in run.steps {
            by_tool.entry(op.tool).or_default().push(*ms);
        }
    }

    let by_tool = by_tool
        .into_iter()
        .map(|(tool, samples)| {
            let count = runs.len() as f64;
            (
                tool,
                json!({
                    "calls": samples.len() as f64 / count,
                    "p50": rounded(percentile(&samples, 50.0)),
                    "p95": rounded(percentile(&samples, 95.0)),
                    "sumPerRun": rounded(samples.iter().sum::<f64>() / count)
                }),
            )
        })
        .collect::<BTreeMap<_, _>>();

    Ok(json!({
        "runs": runs.len(),
        "totalMs": {
            "median": rounded(percentile(&totals, 50.0)),
            "min": rounded(totals.iter().copied().fold(f64::INFINITY, f64::min))
        },
        "byTool": by_tool
    }))
}

const OPEN: Operation = Operation {
    step: "open checkout",
    tool: "browser.navigate",
};
const SUBMIT: Operation = Operation {
    step: "submit shipping",
    tool: "browser.click",
};

#[test]
fn offline_checkout_timing_matches_complete_typescript_samples() {
    let first = Run {
        total_ms: 12.0,
        steps: &[(OPEN, 4.0), (SUBMIT, 7.0)],
    };
    let second = Run {
        total_ms: 18.0,
        steps: &[(OPEN, 8.0), (SUBMIT, 9.0)],
    };

    let report = summarize(&[OPEN, SUBMIT], &[first, second]).unwrap();
    // Complete sample values from the socket-isolated TypeScript comparison.
    assert_eq!(
        report,
        json!({
            "runs": 2,
            "totalMs": {"median": 12.0, "min": 12.0},
            "byTool": {
                "browser.navigate": {"calls": 1.0, "p50": 4.0, "p95": 8.0, "sumPerRun": 6.0},
                "browser.click": {"calls": 1.0, "p50": 7.0, "p95": 9.0, "sumPerRun": 8.0}
            }
        })
    );

    let repeated_tool = Operation {
        step: "confirm shipping",
        ..SUBMIT
    };
    let repeated = Run {
        total_ms: 9.75,
        steps: &[(OPEN, 1.25), (SUBMIT, 2.25), (repeated_tool, 4.0)],
    };
    let report = summarize(&[OPEN, SUBMIT, repeated_tool], &[repeated]).unwrap();
    assert_eq!(report["totalMs"], json!({"median": 9.8, "min": 9.8}));
    assert_eq!(
        report["byTool"]["browser.click"],
        json!({"calls": 2.0, "p50": 2.3, "p95": 4.0, "sumPerRun": 6.3})
    );
}

#[test]
fn offline_checkout_timing_rejects_incompatible_journeys() {
    let wrong_tool = Operation {
        tool: "browser.snapshot",
        ..SUBMIT
    };
    let wrong_step = Operation {
        step: "confirm shipping",
        ..SUBMIT
    };
    for steps in [
        &[(OPEN, 1.0)][..],
        &[(SUBMIT, 7.0), (OPEN, 4.0)],
        &[(OPEN, 4.0), (wrong_tool, 7.0)],
        &[(OPEN, 4.0), (wrong_step, 7.0)],
        &[(OPEN, 4.0), (SUBMIT, 7.0), (SUBMIT, 8.0)],
    ] {
        let complete = Run {
            total_ms: 12.0,
            steps: &[(OPEN, 4.0), (SUBMIT, 7.0)],
        };
        let mismatch = Run {
            total_ms: 2.0,
            steps,
        };
        assert_eq!(
            summarize(&[OPEN, SUBMIT], &[complete, mismatch]),
            Err("sample differs from the planned journey")
        );
    }

    assert_eq!(
        summarize(&[OPEN], &[]),
        Err("benchmark requires a journey and samples")
    );
    for ms in [-1.0, f64::INFINITY, f64::NAN] {
        let invalid_step = Run {
            total_ms: 10.0,
            steps: &[(OPEN, ms)],
        };
        let invalid_total = Run {
            total_ms: ms,
            steps: &[(OPEN, 1.0)],
        };
        for run in [invalid_step, invalid_total] {
            assert_eq!(
                summarize(&[OPEN], &[run]),
                Err("sample has an invalid duration")
            );
        }
    }
}
