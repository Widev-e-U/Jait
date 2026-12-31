//! Task transitions and run status for the persisted plan queue.
//! Only worker execution and verification hold a slot.

use std::{error::Error, fmt};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct InvalidTaskTransition {
    pub from: String,
    pub to: String,
}

impl fmt::Display for InvalidTaskTransition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid task transition {} -> {}", self.from, self.to)
    }
}

impl Error for InvalidTaskTransition {}

impl From<InvalidTaskTransition> for rusqlite::Error {
    fn from(error: InvalidTaskTransition) -> Self {
        Self::ToSqlConversionFailure(Box::new(error))
    }
}

pub(super) fn can_transition_task(from: &str, to: &str) -> bool {
    match from {
        "pending" => matches!(to, "ready" | "blocked" | "cancelled"),
        "ready" => matches!(to, "running" | "cancelled"),
        "running" => matches!(
            to,
            "verifying" | "ready" | "failed" | "interrupted" | "cancelled"
        ),
        "verifying" => matches!(
            to,
            "passed" | "ready" | "failed" | "interrupted" | "cancelled"
        ),
        "failed" => to == "ready",
        "blocked" => matches!(to, "ready" | "pending" | "cancelled"),
        "interrupted" => matches!(to, "ready" | "failed" | "cancelled"),
        _ => false,
    }
}

pub(super) fn assert_task_transition(from: &str, to: &str) -> Result<(), InvalidTaskTransition> {
    if can_transition_task(from, to) {
        Ok(())
    } else {
        Err(InvalidTaskTransition {
            from: from.into(),
            to: to.into(),
        })
    }
}

pub(super) fn is_active_task_state(state: &str) -> bool {
    matches!(state, "running" | "verifying")
}

pub(super) fn derive_run_status(states: &[String]) -> &'static str {
    let has = |state: &str| states.iter().any(|value| value == state);
    if states.iter().any(|s| is_active_task_state(s)) {
        "running"
    } else if has("interrupted") {
        "interrupted"
    } else if has("ready") || has("pending") {
        "running"
    } else if !states.is_empty() && states.iter().all(|s| s == "passed") {
        "passed"
    } else if has("failed") || has("blocked") {
        "failed"
    } else {
        "cancelled"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[cfg_attr(
        not(feature = "reference-tests"),
        ignore = "manual TypeScript comparison"
    )]
    #[test]
    fn all_transitions_and_state_subsets_match_typescript() {
        let output = std::process::Command::new("bun")
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["-e", r#"
                import { TASK_TRANSITIONS, isActiveTaskState, canTransitionTask, assertTaskTransition,
                    InvalidTaskTransitionError, deriveRunStatus } from '../gateway/src/services/orchestration/state-machine.ts';
                const states = Object.keys(TASK_TRANSITIONS);
                const edges = states.flatMap(from => states.map(to => {
                    let failure = null;
                    try { assertTaskTransition(from,to); }
                    catch (e) {
                        if (!(e instanceof InvalidTaskTransitionError)) throw e;
                        failure = [e.from, e.to, e.message];
                    }
                    return [canTransitionTask(from, to), failure];
                }));
                const statuses = Array.from({length: 2 ** states.length}, (_,bits) =>
                    deriveRunStatus(states.filter((_,index) => (bits & (1 << index)) !== 0)));
                console.log(JSON.stringify({states,edges,statuses,active:states.map(isActiveTaskState)}));
            "#])
            .output()
            .expect("Bun is required for the plan reference contract");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let reference: Value = serde_json::from_slice(&output.stdout).unwrap();
        let states: Vec<String> = serde_json::from_value(reference["states"].clone()).unwrap();
        assert_eq!(states.len(), 9);
        assert_eq!(reference["edges"].as_array().unwrap().len(), 81);
        assert_eq!(reference["statuses"].as_array().unwrap().len(), 512);
        for (i, from) in states.iter().enumerate() {
            assert_eq!(is_active_task_state(from), reference["active"][i], "{from}");
            for (j, to) in states.iter().enumerate() {
                let error = assert_task_transition(from, to)
                    .err()
                    .map(|e| json!([e.from, e.to, e.to_string()]));
                assert_eq!(
                    json!([can_transition_task(from, to), error]),
                    reference["edges"][i * states.len() + j],
                    "{from} -> {to}"
                );
            }
        }
        for bits in 0..(1usize << states.len()) {
            let group: Vec<_> = states
                .iter()
                .enumerate()
                .filter(|(index, _)| bits & (1usize << index) != 0)
                .map(|(_, state)| state.clone())
                .collect();
            assert_eq!(
                derive_run_status(&group),
                reference["statuses"][bits],
                "{group:?}"
            );
        }
    }

    #[test]
    fn repeated_states_keep_their_precedence_and_unknown_transitions_are_rejected() {
        for (left, right, expected) in [
            ("passed", "passed", "passed"),
            ("cancelled", "passed", "cancelled"),
            ("interrupted", "blocked", "interrupted"),
            ("interrupted", "verifying", "running"),
            ("interrupted", "ready", "interrupted"),
        ] {
            assert_eq!(
                derive_run_status(&[left.into(), right.into(), left.into()]),
                expected
            );
        }
        assert!(assert_task_transition("unknown", "running").is_err());
        assert!(assert_task_transition("running", "unknown").is_err());
    }
}
