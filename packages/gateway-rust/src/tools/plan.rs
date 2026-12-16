//! Public plan tools. The wire schema aids discovery. Parsing an approved
//! action checks the full request again before any state can change.
use serde_json::{Value, json};
use std::sync::LazyLock;

pub(crate) const READS: &[&str] = &[
    "plan.template.list",
    "plan.run.list",
    "plan.run.status",
    "plan.run.attempts",
    "plan.run.integration",
];
pub(crate) const CHANGES: &[&str] = &[
    "plan.create",
    "plan.run.start",
    "plan.run.cancel",
    "plan.run.resume",
    "plan.run.apply",
    "plan.run.cleanup",
];

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    let read = READS.contains(&name);
    json!({"name":name,"description":description,"category":"agent","page":"chat","source":"builtin","tier":"standard",
        "risk":if read{"low"}else{"high"},"defaultConsentLevel":if read{"none"}else{"dangerous"},
        "parameters":{"type":"object","properties":properties,"required":required,"additionalProperties":false}})
}

fn metadata() -> Vec<Value> {
    let id = json!({"type":"string","minLength":1,"maxLength":200});
    let strings = json!({"type":"array","items":{"type":"string"}});
    let scope = json!({"type":"object","properties":{"reads":strings,"writes":strings,"protects":strings,"protectTests":{"type":"boolean"}}});
    let worker = json!({"type":"object","properties":{"kind":{"type":"string","enum":["none","jait","agent","acp"]},"model":id,"backend":id,"agentId":id,"providerId":id},"required":["kind"]});
    let gate = json!({"type":"object","properties":{"id":id,"label":id,"required":{"type":"boolean"},"check":{"type":"object",
        "description":"Choose kind command, artifact, content, json or review. Give command or path, content rules, JSON schema or review criteria as appropriate."}},"required":["id","label","check"]});
    let tasks = json!({"type":"array","minItems":1,"maxItems":200,"items":{"type":"object",
        "properties":{"id":id,"title":id,"description":{"type":"string","maxLength":4000},"resources":scope,"worker":worker,"dependsOn":strings,
        "maxAttempts":{"type":"integer","minimum":1,"maximum":5},"timeoutSeconds":{"type":"integer","minimum":1,"maximum":86400},
        "priority":{"type":"integer","minimum":-10,"maximum":10},"tools":strings,"verification":{"type":"array","minItems":1,"maxItems":20,"items":gate}},
        "required":["id","title","verification"],"additionalProperties":false}});
    let template = json!({"type":"object","properties":{"id":{"type":"string","minLength":1,"maxLength":100},"params":{"type":"object","additionalProperties":{"type":"string","maxLength":2000}}},"required":["id"]});
    let decisions = json!({"type":"array","maxItems":200,"items":{"type":"object","properties":{
        "taskId":id,"decision":{"type":"string","enum":["retry","fail"]},"note":{"type":"string","minLength":1,"maxLength":500}},
        "required":["taskId","decision","note"],"additionalProperties":false}});
    let run = json!({"runId":id});
    vec![
        tool(
            "plan.template.list",
            "List built-in plan templates with their parameters and tasks.",
            json!({}),
            &[],
        ),
        tool(
            "plan.create",
            "Save proposed tasks for owner approval in the repository Plan view. Supply title and tasks or a template. Omit repoId for the current registered checkout. Each task needs a verification gate. A none worker only checks outputs and cannot write.",
            json!({"repoId":id,"title":id,"tasks":tasks,"template":template}),
            &[],
        ),
        tool(
            "plan.run.list",
            "List your plan runs and their current status.",
            json!({}),
            &[],
        ),
        tool(
            "plan.run.start",
            "Start an approved plan. The owner must have approved each task in the Plan view.",
            json!({"planId":id,"maxWorkers":{"type":"integer","minimum":1,"maximum":8}}),
            &["planId"],
        ),
        tool(
            "plan.run.status",
            "Inspect tasks, worker selections, verification and pending approvals for an owned run.",
            run.clone(),
            &["runId"],
        ),
        tool(
            "plan.run.attempts",
            "Read the attempt history for a task in your plan run.",
            json!({"runId":id,"taskId":id}),
            &["runId", "taskId"],
        ),
        tool(
            "plan.run.integration",
            "Compare a run's review branch with the current branch in the owned checkout.",
            run,
            &["runId"],
        ),
        tool(
            "plan.run.cancel",
            "Stop a plan run and record why it was cancelled.",
            json!({"runId":id,"reason":{"type":"string","minLength":1,"maxLength":500}}),
            &["runId"],
        ),
        tool(
            "plan.run.resume",
            "Resume a paused or interrupted run. Inspect each interrupted task and provide its decision and note.",
            json!({"runId":id,"decisions":decisions}),
            &["runId"],
        ),
        tool(
            "plan.run.apply",
            "Merge a finished run's review branch after approval. Requires a clean tracked checkout. Optional cleanup defaults to true.",
            json!({"runId":id,"allowPartial":{"type":"boolean"},"cleanup":{"type":"boolean"}}),
            &["runId"],
        ),
        tool(
            "plan.run.cleanup",
            "Clean finished workflow worktrees. Optionally delete merged workflow branches.",
            json!({"runId":id,"deleteMergedBranches":{"type":"boolean"}}),
            &["runId"],
        ),
    ]
}
static DEFINITIONS: LazyLock<Vec<Value>> = LazyLock::new(metadata);
pub(crate) fn definitions() -> Vec<Value> {
    DEFINITIONS.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plan_tools_all_and_only_mutations_require_individual_consent() {
        let all = definitions();
        assert_eq!(all.len(), READS.len() + CHANGES.len());
        for name in READS.iter().chain(CHANGES) {
            let rows = all
                .iter()
                .filter(|row| row["name"] == *name)
                .collect::<Vec<_>>();
            assert_eq!(rows.len(), 1);
            assert_eq!(
                rows[0]["defaultConsentLevel"] == "dangerous",
                CHANGES.contains(name)
            );
        }
    }
}
