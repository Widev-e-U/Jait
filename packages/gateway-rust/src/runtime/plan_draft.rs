//! The chat tool writes only proposed tasks to a repository owned by the caller.
use crate::{
    db::worker::DatabaseWorker,
    routes::repositories::RepositoryEventSink,
    security::consent_executor::ToolExecutionContext,
    services::{
        plan_draft,
        plan_templates::{self, MAX_PARAMETER_LENGTH},
        plans::{CreatePlan, PlanService},
        repositories::RepositoryService,
    },
    text::js_trim,
};
use rusqlite::{Transaction, TransactionBehavior};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value, json};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DraftInput {
    #[serde(default, deserialize_with = "present")]
    title: Option<String>,
    #[serde(default, deserialize_with = "present")]
    repo_id: Option<String>,
    #[serde(default, deserialize_with = "present")]
    tasks: Option<Vec<Value>>,
    #[serde(default, deserialize_with = "present")]
    template: Option<TemplateInput>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TemplateInput {
    id: String,
    #[serde(default)]
    params: Map<String, Value>,
}

fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

fn failure(message: impl AsRef<str>) -> Value {
    json!({"ok":false,"message":message.as_ref()})
}

pub(super) async fn create(
    db: &DatabaseWorker,
    events: RepositoryEventSink,
    execution: &ToolExecutionContext,
    input: Value,
) -> Value {
    let Ok(input) = serde_json::from_value::<DraftInput>(input) else {
        return failure("Invalid plan draft arguments");
    };
    let title = input.title.as_deref().map(js_trim);
    if title.is_some_and(|title| !(1..=200).contains(&title.encode_utf16().count()))
        || input
            .repo_id
            .as_deref()
            .is_some_and(|id| !(1..=200).contains(&id.encode_utf16().count()))
    {
        return failure("Invalid plan draft arguments");
    }
    let (title, mut tasks) = match (input.tasks, input.template) {
        (Some(tasks), None) => {
            if tasks.is_empty() || !tasks.iter().all(valid_task_input) {
                return failure("Invalid plan draft arguments");
            }
            let Some(title) = title else {
                return failure("title is required; nothing was saved");
            };
            (title.to_owned(), tasks)
        }
        (None, Some(template)) => {
            if !(1..=100).contains(&template.id.encode_utf16().count())
                || !template.params.values().all(|value| {
                    value
                        .as_str()
                        .is_some_and(|text| text.encode_utf16().count() <= MAX_PARAMETER_LENGTH)
                })
            {
                return failure("Invalid plan draft arguments");
            }
            let filled = match plan_templates::instantiate(&template.id, &template.params) {
                Ok(filled) => filled,
                Err(error) => {
                    return json!({
                        "ok": false,
                        "message": format!("{}; nothing was saved", error["error"].as_str().unwrap_or("Invalid template")),
                        "data": {"issues":error["issues"]},
                    });
                }
            };
            let title = title
                .or_else(|| filled["title"].as_str())
                .expect("template title")
                .to_owned();
            let mut tasks = filled["tasks"].as_array().expect("template tasks").clone();
            for task in &mut tasks {
                task.as_object_mut()
                    .expect("template task")
                    .remove("status");
            }
            (title, tasks)
        }
        _ => {
            return failure(
                "Invalid plan draft arguments: give either tasks or template, not both",
            );
        }
    };
    let owner = execution.user_id.clone();
    if owner.is_empty() {
        return failure("plans need a signed-in owner");
    }
    let project = execution.project_root.to_string_lossy().into_owned();
    let cancellation = execution.cancellation.clone();
    // Validate before taking the SQLite write reservation. Return graph details
    // only after confirming the caller owns the selected repository.
    let validation = plan_draft::validate(&tasks);
    db.run(move |conn| {
        if cancellation.is_cancelled() {
            return Ok(failure("Tool execution cancelled"));
        }
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        let repos = RepositoryService::new(&tx);
        let repo = match input.repo_id.as_deref() {
            Some(id) => repos.get(id)?,
            None => repos.find_by_path(&project, Some(&owner))?,
        };
        let Some(repo) = repo.filter(|repo| repo.user_id.as_deref() == Some(&owner)) else {
            return Ok(if input.repo_id.is_some() {
                failure("Repository not found")
            } else {
                failure(format!("No repository of yours is registered at {project}; pass repoId"))
            });
        };
        let order = match validation {
            Ok(order) => order,
            Err(issues) => return Ok(json!({
                "ok":false,"message":"Plan is invalid; nothing was saved","data":{"issues":issues},
            })),
        };
        for task in &mut tasks {
            let task = task.as_object_mut().expect("validated task");
            task.entry("description").or_insert_with(|| json!(""));
            task.insert("status".into(), json!("proposed"));
        }
        if cancellation.is_cancelled() {
            return Ok(failure("Tool execution cancelled"));
        }
        let plan = PlanService::new(&tx).create(CreatePlan {
            repo_id: repo.id,
            user_id: Some(owner.clone()),
            title,
            tasks: Some(tasks),
        })?;
        tx.commit()?;
        events(&owner, "plan.created", json!({"plan":plan}));
        Ok(json!({
            "ok": true,
            "message": format!(
                "Draft plan \"{}\" saved with {} proposed task(s) in {}. The owner must approve each task in the repository's Plan view before plan.run.start can run it.",
                plan.title, plan.tasks.len(), repo.name,
            ),
            "data": {"planId":plan.id,"repoId":plan.repo_id,"approvalRequired":true,"order":order,"plan":plan},
        }))
    }).await.unwrap_or_else(|_| failure("Internal Server Error"))
}

fn valid_task_input(task: &Value) -> bool {
    let Some(task) = task.as_object() else {
        return false;
    };
    task.contains_key("id")
        && task.contains_key("title")
        && task.contains_key("verification")
        && task.iter().all(|(field, value)| match field.as_str() {
            "id" | "title" | "description" => value.is_string(),
            "dependsOn" | "tools" => value
                .as_array()
                .is_some_and(|values| values.iter().all(Value::is_string)),
            "maxAttempts" | "timeoutSeconds" | "priority" => value.is_number(),
            "verification" => value.is_array(),
            "resources" | "worker" => true,
            _ => false,
        })
}
