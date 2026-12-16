use super::{ToolResult, bad_input, id, only, refused};
use crate::{
    services::{plan_runs::draft_order, plan_templates},
    text::js_trim,
};
use serde_json::{Value, json};

pub(super) struct Draft {
    pub repo: Option<String>,
    pub title: String,
    pub tasks: Vec<Value>,
    pub order: Vec<String>,
}

impl Draft {
    pub fn parse(input: &Value) -> Result<Self, ToolResult> {
        only(input, &["title", "repoId", "tasks", "template"])?;
        let repo = input.get("repoId").map(|v| id(v, 200)).transpose()?;
        let title = input
            .get("title")
            .map(|v| {
                let title = js_trim(v.as_str().ok_or_else(bad_input)?);
                if !(1..=200).contains(&title.encode_utf16().count()) {
                    return Err(bad_input());
                }
                Ok(title.to_owned())
            })
            .transpose()?;
        let (title, mut tasks) = match (input.get("tasks"), input.get("template")) {
            (Some(Value::Array(tasks)), None) => (
                title.ok_or_else(|| refused("A title is required to draft explicit tasks."))?,
                tasks.clone(),
            ),
            (None, Some(template)) => {
                only(template, &["id", "params"])?;
                let key = id(&template["id"], 100)?;
                let empty = serde_json::Map::new();
                let params = match template.get("params") {
                    Some(Value::Object(params))
                        if params.values().all(|v| {
                            v.as_str().is_some_and(|s| {
                                s.encode_utf16().count() <= plan_templates::MAX_PARAMETER_LENGTH
                            })
                        }) =>
                    {
                        params
                    }
                    None => &empty,
                    _ => return Err(bad_input()),
                };
                let filled =
                    plan_templates::instantiate(&key, params).map_err(|error| ToolResult {
                        ok: false,
                        message: error["error"]
                            .as_str()
                            .unwrap_or("Invalid template")
                            .to_owned(),
                        data: Some(json!({"issues":error["issues"]})),
                    })?;
                let mut tasks = filled["tasks"].as_array().cloned().ok_or_else(bad_input)?;
                for task in &mut tasks {
                    task.as_object_mut().ok_or_else(bad_input)?.remove("status");
                }
                (title.unwrap_or(id(&filled["title"], 200)?), tasks)
            }
            _ => return Err(refused("Provide either tasks or a template.")),
        };
        if !(1..=200).contains(&tasks.len()) {
            return Err(bad_input());
        }
        for task in &tasks {
            only(
                task,
                &[
                    "id",
                    "title",
                    "description",
                    "dependsOn",
                    "resources",
                    "worker",
                    "tools",
                    "maxAttempts",
                    "timeoutSeconds",
                    "priority",
                    "verification",
                ],
            )?;
        }
        let order = draft_order(&tasks).map_err(|issues| ToolResult {
            ok: false,
            message: "The plan is invalid. No draft was saved.".into(),
            data: Some(json!({"issues":issues})),
        })?;
        for task in &mut tasks {
            if task.get("description").is_none() {
                task["description"] = json!("");
            }
            task["status"] = json!("proposed");
        }
        Ok(Self {
            repo,
            title,
            tasks,
            order,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn task() -> Value {
        json!({"id":"check","title":"Verify","worker":{"kind":"none"},"resources":{"reads":["report"]},
        "verification":[{"id":"gate","label":"Report","check":{"kind":"artifact","path":"report"}}]})
    }
    #[test]
    fn plan_tools_drafts_cannot_smuggle_approval_or_skip_graph_checks() {
        let mut input = json!({"title":"  New  ","tasks":[task()]});
        let draft = Draft::parse(&input).ok().unwrap();
        assert_eq!(draft.title, "New");
        assert_eq!(draft.order, ["check"]);
        assert_eq!(draft.tasks[0]["status"], "proposed");
        for (field, value) in [
            ("status", json!("approved")),
            ("verification", json!([])),
            ("dependsOn", json!(["absent"])),
            ("userId", json!("test")),
            ("tools", json!([])),
        ] {
            let mut bad = input.clone();
            bad["tasks"][0][field] = value;
            assert!(Draft::parse(&bad).is_err());
        }
        input["template"] = json!({"id":"docs-update"});
        assert!(Draft::parse(&input).is_err());
    }
    #[test]
    fn plan_tools_builtins_use_the_same_gate_and_worker_validation() {
        let catalog: Value = serde_json::from_str(plan_templates::CATALOG_JSON).unwrap();
        for row in catalog["templates"].as_array().unwrap() {
            let mut params = serde_json::Map::new();
            for p in row["parameters"].as_array().unwrap() {
                let name = p["name"].as_str().unwrap();
                params.insert(name.into(), json!(format!("test-{name}")));
            }
            let draft = Draft::parse(&json!({"template":{"id":row["id"],"params":params}}))
                .unwrap_or_else(|e| panic!("{}: {} {:?}", row["id"], e.message, e.data));
            assert!(
                !draft.tasks.is_empty() && draft.tasks.iter().all(|t| t["status"] == "proposed")
            );
        }
    }
}
