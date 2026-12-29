//! Device-side, project-relative file operations for the explicit node
//! command. Only the authenticated primary supplies a project root. Tool
//! arguments can narrow that root but never choose a different one.
use super::{BlockingLane, PrimaryLink};
use crate::{
    runtime::chat_tools::relative,
    security::{path_guard::PathGuard, scoped_file::ScopedFileRoot},
    services::{
        plan_runs::workflow_path,
        primary_link::{ResponseKind, error_response, result_response},
        project_search::{
            ProjectRoot,
            primary_bridge::{PrimarySearchCall, PrimarySearchDispatch},
        },
    },
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Map, Value, json};
use std::{
    io,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

pub(super) const TOOLS: &[&str] = &[
    "read",
    "file.read",
    "edit",
    "file.write",
    "file.patch",
    "file.list",
    "file.stat",
    "image.view",
    "search",
    "file.search",
];

const MAX_CONTENT: usize = 1024 * 1024;
const MAX_ENTRIES: usize = 4096;
const MAX_LIST_BYTES: usize = 512 * 1024;
const DENIED: &str = "Device path is invalid or outside the project";
const UNAVAILABLE: &str = "Device filesystem operation failed";

struct Project {
    base: PathBuf,
    state: PathBuf,
    root: ScopedFileRoot,
}

fn allowed(base: &Path, path: &Path, state: &Path) -> bool {
    if path.starts_with(state) {
        return false;
    }
    let Ok(relative) = path.strip_prefix(base) else {
        return false;
    };
    relative.as_os_str().is_empty()
        || relative
            .to_str()
            .is_some_and(|s| workflow_path(s).as_deref() == Some(s))
}

impl Project {
    fn open(base: PathBuf, state: PathBuf) -> Result<Self, &'static str> {
        if !base.is_absolute()
            || base.parent().is_none()
            || base.starts_with(&state)
            || std::env::home_dir().as_deref() == Some(&base)
            || base.components().any(|c| match c {
                Component::RootDir => false,
                Component::Normal(name) => name.to_str().is_none_or(|s| {
                    s.chars().any(char::is_control)
                        || matches!(s, ".ssh" | ".gnupg" | ".aws" | ".azure" | ".git" | ".env")
                        || s.starts_with(".env.")
                }),
                _ => true,
            })
        {
            return Err(DENIED);
        }
        relative(&base, ".").map_err(|_| DENIED)?;
        let root = ScopedFileRoot::open_canonical(&base).map_err(|_| DENIED)?;
        Ok(Self { base, state, root })
    }

    fn path(&self, requested: &str, allow_missing: bool) -> Result<PathBuf, &'static str> {
        if requested.is_empty()
            || requested.len() > 4096
            || requested.trim() != requested
            || requested.chars().any(char::is_control)
            || Path::new(requested)
                .components()
                .any(|c| c == Component::ParentDir)
        {
            return Err(DENIED);
        }
        let path = relative(&self.base, requested).map_err(|_| DENIED)?;
        if !allowed(&self.base, &self.base.join(&path), &self.state) {
            return Err(DENIED);
        }
        // The root and individual paths retain their existing allowlist and
        // directory handles. Also reject an alias introduced before dispatch.
        PathGuard::new(&self.base, &[], true)
            .map_err(|_| DENIED)?
            .validate_canonical_path(requested, allow_missing)
            .map_err(|error| {
                if error.is::<io::Error>() {
                    UNAVAILABLE
                } else {
                    DENIED
                }
            })?;
        Ok(path)
    }

    fn search(&self, path: &Path) -> Result<ProjectRoot, &'static str> {
        let target = self.base.join(path);
        let state = self.state.clone();
        let base = self.base.clone();
        let root = ProjectRoot::open(&target).map_err(|_| DENIED)?;
        Ok(root.with_access(Arc::new(move |entry| allowed(&base, entry, &state))))
    }

    fn list(&self, path: &Path, names: bool) -> Result<Value, &'static str> {
        let mut entries = Vec::new();
        let mut size = 0;
        self.root
            .visit_dir(path, |entry| {
                let Ok(name) = entry.file_name().into_string() else {
                    return Ok(());
                };
                let relative = path.join(&name);
                let absolute = self.base.join(&relative);
                if !allowed(&self.base, &absolute, &self.state) {
                    return Ok(());
                }
                let kind = entry.file_type()?;
                if !kind.is_dir() && !kind.is_file() {
                    return Ok(());
                }
                if kind.is_file() && self.root.metadata(&relative)?.nlink() != 1 {
                    return Ok(());
                }
                size += absolute.as_os_str().len() + name.len() + 64;
                if entries.len() >= MAX_ENTRIES || size > MAX_LIST_BYTES {
                    return Err(io::Error::other("Device listing exceeds limit"));
                }
                entries.push((name, absolute, kind.is_dir()));
                Ok(())
            })
            .map_err(|_| UNAVAILABLE)?;
        entries.sort();
        Ok(Value::Array(
            entries
                .into_iter()
                .map(|(name, path, dir)| {
                    if names {
                        Value::String(if dir { format!("{name}/") } else { name })
                    } else {
                        json!({"name":name,"path":path,"type":if dir {"dir"} else {"file"}})
                    }
                })
                .collect(),
        ))
    }

    fn operation(
        &self,
        op: &str,
        path: &Path,
        args: &Map<String, Value>,
    ) -> Result<Value, &'static str> {
        let field = |key: &str| {
            args.get(key)
                .and_then(Value::as_str)
                .filter(|s| s.len() <= MAX_CONTENT)
                .ok_or("Missing or oversized device file argument")
        };
        match op {
            "stat" => {
                let info = self.root.metadata(path).map_err(|_| UNAVAILABLE)?;
                if !info.is_dir() && (!info.is_file() || info.nlink() != 1) {
                    return Err(DENIED);
                }
                let date = chrono::DateTime::<chrono::Utc>::from(
                    info.modified().map_err(|_| UNAVAILABLE)?,
                );
                Ok(
                    json!({"size":info.len(),"isDirectory":info.is_dir(),"modified":date.to_rfc3339_opts(chrono::SecondsFormat::Millis,true)}),
                )
            }
            "read" | "git-file-read" => {
                let raw = self.root.read(path).map_err(|_| UNAVAILABLE)?;
                let text = String::from_utf8(raw).map_err(|_| "File is not valid UTF-8")?;
                Ok(json!({"content":text,"size":text.encode_utf16().count()}))
            }
            "image" => {
                let bytes = self.root.read(path).map_err(|_| UNAVAILABLE)?;
                Ok(
                    json!({"path":self.base.join(path),"base64":STANDARD.encode(&bytes),"size":bytes.len()}),
                )
            }
            "write" => {
                let content = field("content")?;
                self.root
                    .write_file(path, content.as_bytes())
                    .map_err(|_| UNAVAILABLE)?;
                Ok(json!({"ok":true,"size":content.encode_utf16().count()}))
            }
            "patch" => {
                let (search, replace) = (field("search")?, field("replace")?);
                if search.is_empty() {
                    return Err("Missing search text");
                }
                let text = String::from_utf8(self.root.read(path).map_err(|_| UNAVAILABLE)?)
                    .map_err(|_| "File is not valid UTF-8")?;
                if !text.contains(search) {
                    return Ok(json!({"matched":false}));
                }
                let next = text.replacen(search, replace, 1);
                if next.len() > MAX_CONTENT {
                    return Err("Patched file exceeds limit");
                }
                self.root
                    .write_existing_checked(path, next.as_bytes(), || {
                        if self.root.read(path)? != text.as_bytes() {
                            return Err(io::Error::other("File changed before patch"));
                        }
                        Ok(())
                    })
                    .map_err(|_| UNAVAILABLE)?;
                Ok(json!({"matched":true}))
            }
            "mkdir" => {
                self.root.ensure_directory(path).map_err(|_| UNAVAILABLE)?;
                Ok(json!({"ok":true}))
            }
            "list" | "readdir" => self.list(path, op == "list"),
            _ => Err("Unsupported device filesystem operation"),
        }
    }
}

enum Answer {
    Value(Value),
    Search(ProjectRoot, PrimarySearchCall),
}

fn perform(
    project: Project,
    tool: bool,
    name: &str,
    mut args: Map<String, Value>,
) -> Result<Answer, &'static str> {
    let (op, message) = if tool {
        match name {
            "read" | "file.read" => ("read", "File read"),
            "edit" | "file.write" => ("write", "File written"),
            "file.patch" => ("patch", "File patched"),
            "file.list" => ("readdir", "Directory listed"),
            "file.stat" => ("stat", "File stat"),
            "image.view" => ("image", "Image read"),
            "search" | "file.search" => ("search-project", ""),
            _ => return Err("Unsupported device tool"),
        }
    } else {
        if !crate::services::primary_link::FS_OPS.contains(&name) {
            return Err("Unsupported device filesystem operation");
        }
        (name, "")
    };
    let requested = match args.get("path") {
        Some(Value::String(path)) => path.as_str(),
        None if matches!(op, "readdir" | "list" | "search-project") => ".",
        _ => return Err(DENIED),
    };
    let path = project.path(requested, matches!(op, "write" | "mkdir"))?;
    if op == "search-project" {
        let root = project.search(&path)?;
        let call = if tool {
            args.remove("path");
            PrimarySearchCall::Tool(args)
        } else {
            args.insert("path".into(), json!(root.path()));
            PrimarySearchCall::Fs(args)
        };
        return Ok(Answer::Search(root, call));
    }
    let data = project.operation(op, &path, &args)?;
    Ok(Answer::Value(if !tool {
        data
    } else if op == "patch" && data["matched"] == false {
        json!({"ok":false,"message":format!("Search string not found in {requested}")})
    } else {
        let message = if op == "image" {
            format!(
                "Read {} bytes from {}",
                data["size"],
                project.base.join(path).display()
            )
        } else {
            message.to_owned()
        };
        json!({"ok":true,"message":message,"data":data})
    }))
}

/// Keep the opened directory alive until the process exits, so renames
/// and symlink swaps cannot redirect the working directory after validation.
pub(super) fn working_directory(
    root: String,
    state: PathBuf,
    cwd: &str,
) -> Result<ScopedFileRoot, &'static str> {
    let project = Project::open(PathBuf::from(root), state)?;
    let relative = project.path(cwd, false)?;
    if relative.as_os_str().is_empty() {
        Ok(project.root)
    } else {
        project.root.open_directory(&relative).map_err(|_| DENIED)
    }
}

impl PrimaryLink {
    pub(super) async fn files(
        &self,
        kind: ResponseKind,
        request: Value,
        name: String,
        args: Map<String, Value>,
        project: Option<String>,
    ) -> Value {
        let Some(state) = self.pairing_path.parent().and_then(Path::parent) else {
            return error_response(kind, Some(request), DENIED);
        };
        let Some(root) = project.filter(|s| !s.is_empty() && s.len() <= 4096) else {
            return error_response(kind, Some(request), DENIED);
        };
        let state = state.to_owned();
        let tool = kind == ResponseKind::ToolOp;
        let lane = &self.filesystem_lane;
        let result = run(lane, move || {
            let scope = Project::open(PathBuf::from(root), state)?;
            perform(scope, tool, &name, args)
        })
        .await;
        match result {
            Ok(data) => result_response(kind, Some(request), data),
            Err(error) if tool => {
                result_response(kind, Some(request), json!({"ok":false,"message":error}))
            }
            Err(error) => error_response(kind, Some(request), error),
        }
    }
}

async fn run(
    lane: &BlockingLane,
    operation: impl FnOnce() -> Result<Answer, &'static str> + Send + 'static,
) -> Result<Value, &'static str> {
    match lane.run(operation).await.map_err(|_| UNAVAILABLE)?? {
        Answer::Value(data) => Ok(data),
        Answer::Search(root, call) => PrimarySearchDispatch {
            root,
            lane: lane.clone(),
        }
        .run(call)
        .await
        .map_err(|_| "Project search failed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn device_paths_recheck_aliases_and_keep_descriptor_protections() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("device-paths-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("root/inside")).unwrap();
        let dir = dir.canonicalize().unwrap();
        let root = dir.join("root");
        let project = Project::open(root.clone(), dir.join("state")).unwrap();
        let requested = "inside/test.txt";
        assert!(project.path(requested, false).is_err());
        let target = project.path(requested, true).unwrap();
        assert!(!root.join(&target).exists());
        let mut args = Map::new();
        args.insert("content".into(), json!("scoped"));
        project.operation("write", &target, &args).unwrap();
        assert_eq!(project.path(requested, false).unwrap(), target);
        assert_eq!(
            project.operation("read", &target, &Map::new()).unwrap()["content"],
            "scoped"
        );
        symlink("inside", root.join("alias")).unwrap();
        assert!(project.path("alias/test.txt", false).is_err());
        assert!(project.path("alias/new.txt", true).is_err());
        assert!(project.path("../other", true).is_err());
        fs::hard_link(root.join(&target), dir.join("linked")).unwrap();
        assert!(project.operation("stat", &target, &Map::new()).is_err());
        fs::rename(&root, dir.join("moved")).unwrap();
        symlink("moved", &root).unwrap();
        assert!(project.path(requested, false).is_err());
        assert!(project.path("fresh.txt", true).is_err());
        assert_eq!(fs::read_to_string(dir.join("linked")).unwrap(), "scoped");
    }
}
