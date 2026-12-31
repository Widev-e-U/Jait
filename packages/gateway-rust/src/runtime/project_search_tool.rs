//! Expose the bounded project search service on the same per-turn authority
//! as file.read. A request for a single file cannot widen to its siblings.
use crate::{
    execution::process_runner::ProcessCancellation,
    runtime::{blocking::BlockingLane, chat_tools::relative},
    security::project_source_restrictions::ProjectSourceRestrictions,
    services::{
        plan_runs::workflow_path,
        project_search::{Budgets, Cancellation, ProjectRoot, ProjectSearch, SearchOptions},
    },
    tools::core_search::{SearchError, SearchTool},
};
use serde_json::{Value, json};
use std::{
    num::NonZeroU16,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};

static LANE: LazyLock<BlockingLane> =
    LazyLock::new(|| BlockingLane::new(NonZeroU16::new(2).unwrap()));

fn denied() -> SearchError {
    SearchError::Error("Search path is unavailable or outside the project.".into())
}

fn prepare(
    project: PathBuf,
    path: String,
    sources: ProjectSourceRestrictions,
) -> Result<(ProjectRoot, Option<PathBuf>), SearchError> {
    let inside = relative(&project, &path).map_err(|_| denied())?;
    if !inside.as_os_str().is_empty()
        && !inside
            .to_str()
            .is_some_and(|p| workflow_path(p).as_deref() == Some(p))
    {
        return Err(denied());
    }
    let base = ProjectRoot::open(&project)
        .and_then(|root| root.with_source_restrictions(sources.clone()))
        .map_err(|_| denied())?;
    let requested = base.path().join(&inside);
    let single = if inside.as_os_str().is_empty() {
        false
    } else {
        let meta = base
            .metadata(inside.to_str().ok_or_else(denied)?)
            .map_err(|_| denied())?;
        if !meta.is_dir() && !meta.is_file() {
            return Err(denied());
        }
        meta.is_file()
    };
    let dir = if single {
        requested.parent().ok_or_else(denied)?
    } else {
        &requested
    };
    let root = if inside.as_os_str().is_empty() {
        base
    } else {
        ProjectRoot::open(dir)
            .and_then(|root| root.with_source_restrictions(sources))
            .map_err(|_| denied())?
    };
    let target = single.then_some(requested);
    let only = target.clone();
    let dir = root.path().to_owned();
    Ok((
        root.with_access(Arc::new(move |path| {
            if path == dir {
                return true;
            }
            if let Some(only) = &only {
                return path == only;
            }
            path.strip_prefix(&dir)
                .ok()
                .and_then(Path::to_str)
                .is_some_and(|p| workflow_path(p).as_deref() == Some(p))
        })),
        target,
    ))
}

async fn run(
    project: PathBuf,
    input: &Value,
    cancel: &ProcessCancellation,
    sources: ProjectSourceRestrictions,
) -> Result<Value, SearchError> {
    let path = match input.get("path") {
        Some(Value::String(p)) => p.clone(),
        None => ".".to_owned(),
        _ => return Err(denied()),
    };
    if cancel.is_cancelled() {
        return Err(SearchError::Error("Search cancelled.".into()));
    }
    let (root, single) = LANE
        .run(move || prepare(project, path, sources))
        .await
        .map_err(|_| denied())??;
    let mut scoped = input.clone();
    if let Some(arguments) = scoped.as_object_mut() {
        arguments.remove("path");
        if single.is_some() {
            // The named file is the entire authorized input. Even parent
            // ignore files are outside it. No glob can add a second file.
            arguments.remove("include");
            arguments.insert("includeIgnoredFiles".into(), json!(true));
        }
    }
    let tool = SearchTool::new(Arc::new(move |op, args| {
        let root = root.clone();
        Box::pin(async move {
            match op {
                "resolve" => Ok(json!(root.path())),
                "stat" => Ok(json!({"isFile":false})),
                "search" => {
                    if args["root"].as_str() != root.path().to_str() {
                        return Err(denied());
                    }
                    let mut options = args.clone();
                    options.as_object_mut().ok_or_else(denied)?.remove("root");
                    let options: SearchOptions =
                        serde_json::from_value(options).map_err(|_| denied())?;
                    let results = ProjectSearch::new(LANE.clone())
                        .search(root, options, Budgets::default(), Cancellation::default())
                        .await
                        .map_err(|e| SearchError::Error(e.to_string()))?;
                    serde_json::to_value(results).map_err(|_| denied())
                }
                _ => Err(denied()),
            }
        })
    }));
    tokio::select! {
        biased;
        _=cancel.wait_cancelled()=>Err(SearchError::Error("Search cancelled.".into())),
        outcome=tool.execute(&scoped,&Value::Null)=>outcome,
    }
}

pub(super) async fn execute(
    project: PathBuf,
    input: &Value,
    cancel: &ProcessCancellation,
    sources: ProjectSourceRestrictions,
) -> Value {
    match run(project, input, cancel, sources).await {
        Ok(result) => result,
        Err(SearchError::Error(e)) => json!({"ok":false,"message":e}),
        Err(_) => json!({"ok":false,"message":"Search unavailable."}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[tokio::test]
    async fn search_tool_limits_file_and_content_search_to_the_named_file() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("project-search-file-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("notes")).unwrap();
        let root = root.canonicalize().unwrap();
        let selected = "notes/shared-selected.txt";
        let sibling = "notes/shared-neighbor.txt";
        fs::write(root.join(selected), "shared marker\n").unwrap();
        fs::write(
            root.join(sibling),
            "shared marker in the neighboring file\n",
        )
        .unwrap();
        let cancel = ProcessCancellation::default();
        let files = execute(
            root.clone(),
            &json!({"pattern":"shared","path":selected,"mode":"files","include":"*.txt"}),
            &cancel,
            ProjectSourceRestrictions::default(),
        )
        .await;
        let lines = execute(
            root.clone(),
            &json!({"pattern":"shared","path":selected,"mode":"content","include":"*.txt"}),
            &cancel,
            ProjectSourceRestrictions::default(),
        )
        .await;
        fs::remove_dir_all(&root).unwrap();
        let selected = root.join(selected);
        assert_eq!(files["ok"], true, "{files}");
        assert_eq!(files["data"]["files"], json!([selected]));
        assert_eq!(lines["ok"], true, "{lines}");
        assert_eq!(
            lines["data"]["matches"],
            json!([{"file":selected,"line":1,"content":"shared marker"}])
        );
    }
}
