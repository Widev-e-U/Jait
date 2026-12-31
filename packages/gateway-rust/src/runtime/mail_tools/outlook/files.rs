//! Project files used in Outlook actions. Bind approval to the project, the
//! open root directory and (for uploads) a digest of the bytes being sent.
use super::{EmailAccount, MailTools, ToolExecutionContext, ToolResult, denied, invalid};
use crate::{
    runtime::{blocking::BlockingLane, chat_tools::relative},
    security::{
        project_source_restrictions::ProjectSourceRestrictions, scoped_file::ScopedFileRoot,
    },
    services::{
        email::outlook::attachments::MAX_BYTES, plan_runs::workflow_path, projects::ProjectService,
        users::UserService,
    },
    tools::tool_names::is_tool_disabled,
};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read},
    num::NonZeroU16,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Weak},
};

static FILES: LazyLock<BlockingLane> =
    LazyLock::new(|| BlockingLane::new(NonZeroU16::new(2).unwrap()));
const SAVE: &str = "email_attachment_save";
const ADD: &str = "email_draft_attachment_add";
pub(super) fn paired_path(path: Option<&str>) -> Result<&str, ToolResult> {
    let path = path.ok_or_else(refused)?;
    if workflow_path(path).as_deref() != Some(path)
        || path.contains(['\\', ':'])
        || path.split('/').any(|p| matches!(p, "" | "." | ".."))
    {
        return Err(refused());
    }
    Ok(path)
}
fn refused() -> ToolResult {
    invalid(
        "Choose a permitted relative path in an active, local project you own. Downloads require a new file and uploads require a regular file up to 25 MiB.",
    )
}
fn changed() -> ToolResult {
    invalid("The project or file changed during approval. Review the current file and try again.")
}

#[derive(PartialEq, Eq)]
struct Project {
    id: String,
    root: PathBuf,
    state: PathBuf,
}

async fn project(
    tool: &str,
    service: &MailTools,
    ctx: &ToolExecutionContext,
) -> Result<(Project, ProjectSourceRestrictions), ToolResult> {
    service.authorize(tool, ctx).await?;
    let owner = ctx.user_id.clone();
    let session = ctx.session_id.clone();
    let root = ctx.project_root.clone();
    let reads_source = tool == ADD;
    let file_tool = match tool {
        ADD => "file.read",
        SAVE => "file.write",
        _ => return Err(denied()),
    };
    let project = service
        .auth
        .with_database(move |db| {
            let Some(row) = crate::routes::chat::actions::personal_session(db, &owner, &session)
            else {
                return Ok(None);
            };
            let Some(id) = row.project_id else {
                return Ok(None);
            };
            let Some(record) = ProjectService::new(db).get(&id, Some(&owner))? else {
                return Ok(None);
            };
            let disabled = UserService::new(db)
                .get_settings(&owner)?
                .disabled_tools
                .into_iter()
                .collect();
            if record.status.as_deref() != Some("active")
                || record.root_path.as_deref().map(Path::new) != Some(root.as_path())
                || row.project_path.as_deref().map(Path::new) != Some(root.as_path())
                || is_tool_disabled(file_tool, &disabled)
            {
                return Ok(None);
            }
            let Some(state) = db
                .path()
                .map(Path::new)
                .filter(|p| p.is_absolute())
                .and_then(Path::parent)
            else {
                return Ok(None);
            };
            let sources = if reads_source {
                ProjectSourceRestrictions::load(db, &owner)?
            } else {
                ProjectSourceRestrictions::default()
            };
            Ok(Some((
                Project {
                    id,
                    root,
                    state: state.to_owned(),
                },
                sources,
            )))
        })
        .await
        .map_err(|_| denied())?
        .ok_or_else(refused)?;
    if ctx.cancellation.is_cancelled() {
        return Err(denied());
    }
    Ok(project)
}

pub(super) struct Review {
    project: Project,
    root: Arc<ScopedFileRoot>,
    path: PathBuf,
    digest: Option<[u8; 32]>,
}

fn read(
    root: &ScopedFileRoot,
    base: &Path,
    path: &Path,
    sources: &ProjectSourceRestrictions,
) -> Result<(Vec<u8>, [u8; 32], File), ToolResult> {
    let source = base.join(path);
    sources.check_path(&source).map_err(invalid)?;
    let file = root.open_regular(path).map_err(|_| refused())?;
    sources.check_open_source(&source, &file).map_err(invalid)?;
    if file.metadata().map_err(|_| refused())?.len() > MAX_BYTES as u64 {
        return Err(refused());
    }
    let mut bytes = Vec::new();
    (&file)
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| refused())?;
    if bytes.len() > MAX_BYTES {
        return Err(refused());
    }
    let digest = Sha256::digest(&bytes).into();
    Ok((bytes, digest, file))
}

fn same(root: &Path, approved: &ScopedFileRoot) -> io::Result<()> {
    if approved.same_directory(&ScopedFileRoot::open_canonical(root)?)? {
        Ok(())
    } else {
        Err(io::Error::other("Project root changed"))
    }
}

impl Review {
    pub(super) async fn prepare(
        tool: &str,
        service: &MailTools,
        ctx: &ToolExecutionContext,
        preview: &mut Map<String, Value>,
    ) -> Result<Option<Self>, ToolResult> {
        if !matches!(tool, SAVE | ADD) {
            return Ok(None);
        }
        let (project, sources) = project(tool, service, ctx).await?;
        let path = preview
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(refused)?
            .to_owned();
        let upload = tool == ADD;
        let (review, info) = FILES
            .run(move || Self::inspect(project, path, upload, &sources))
            .await
            .map_err(|_| refused())??;
        if ctx.cancellation.is_cancelled() {
            return Err(denied());
        }
        preview.insert("projectRoot".into(), json!(review.project.root));
        if let Some(info) = info {
            preview.insert("file".into(), info);
        }
        Ok(Some(review))
    }

    fn inspect(
        project: Project,
        requested: String,
        upload: bool,
        sources: &ProjectSourceRestrictions,
    ) -> Result<(Self, Option<Value>), ToolResult> {
        let base = &project.root;
        let path = relative(base, &requested).map_err(|_| refused())?;
        if !base.is_absolute()
            || base.parent().is_none()
            || std::env::home_dir().as_ref() == Some(base)
            || path != Path::new(&requested)
            || requested == "."
            || workflow_path(&requested).as_deref() != Some(requested.as_str())
            || base.join(&path).starts_with(&project.state)
        {
            return Err(refused());
        }
        let root = Arc::new(ScopedFileRoot::open_canonical(base).map_err(|_| refused())?);
        let mut info = None;
        let digest = if upload {
            let (bytes, hash, _) = read(&root, base, &path, sources)?;
            info = Some(json!({"size":bytes.len(),"sha256":hex::encode(hash)}));
            Some(hash)
        } else {
            if !matches!(root.metadata(&path),Err(e) if e.kind()==io::ErrorKind::NotFound) {
                return Err(refused());
            }
            None
        };
        Ok((
            Self {
                project,
                root,
                path,
                digest,
            },
            info,
        ))
    }

    async fn recheck(
        &self,
        tool: &str,
        service: &MailTools,
        ctx: &ToolExecutionContext,
    ) -> Result<ProjectSourceRestrictions, ToolResult> {
        let (project, sources) = project(tool, service, ctx).await?;
        if self.project != project {
            return Err(changed());
        }
        Ok(sources)
    }

    pub(super) async fn execute(
        &self,
        tool: &str,
        service: &MailTools,
        ctx: &ToolExecutionContext,
        account: &EmailAccount,
        args: &Value,
    ) -> Result<Value, ToolResult> {
        let id = args["id"].as_str().ok_or_else(denied)?;
        if args["path"].as_str() != self.path.to_str() || (tool == ADD) != self.digest.is_some() {
            return Err(denied());
        }
        self.recheck(tool, service, ctx).await?;
        let target = service
            .email
            .write_target(Some(&ctx.user_id), Some(&account.id), Some(account))
            .await
            .map_err(invalid)?;
        let base = self.project.root.clone();
        let root = self.root.clone();
        let path = self.path.clone();
        let mut data = if let Some(expected) = self.digest {
            let name = self
                .path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(refused)?;
            let sources = self.recheck(tool, service, ctx).await?;
            let (bytes, file) = FILES
                .run(move || {
                    same(&base, &root).map_err(|_| changed())?;
                    let (bytes, actual, file) = read(&root, &base, &path, &sources)?;
                    if actual != expected {
                        return Err(changed());
                    }
                    Ok((bytes, file))
                })
                .await
                .map_err(|_| refused())??;
            let sources = self.recheck(tool, service, ctx).await?;
            if !sources.is_empty() {
                let source = self.project.root.join(&self.path);
                FILES
                    .run(move || sources.check_open_source(&source, &file))
                    .await
                    .map_err(|_| refused())?
                    .map_err(invalid)?;
            }
            target
                .add_attachment(id, name, bytes)
                .await
                .map_err(invalid)?
        } else {
            let attachment = args["attachmentId"].as_str().ok_or_else(denied)?;
            self.recheck(tool, service, ctx).await?;
            let (info, bytes) = target
                .download_attachment(id, attachment)
                .await
                .map_err(invalid)?;
            let size = bytes.len();
            let current = service
                .email
                .resolve_account(Some(&ctx.user_id), Some(&account.id))
                .await
                .map_err(invalid)?;
            if &current != account {
                return Err(denied());
            }
            self.recheck(tool, service, ctx).await?;
            let live = Arc::new(());
            let guard = Pending {
                live: Arc::downgrade(&live),
                cancel: ctx.cancellation.clone(),
            };
            let result = FILES
                .run(move || guard.save(&root, &base, &path, &bytes))
                .await;
            drop(live);
            result.map_err(|_| refused())?.map_err(|_| refused())?;
            json!({"path":self.path,"name":info["name"],"contentType":info["contentType"],"size":size})
        };
        data["accountId"] = json!(account.id);
        Ok(data)
    }
}

/// A dropped or timed-out tool cannot publish bytes left on a blocking worker.
struct Pending {
    live: Weak<()>,
    cancel: crate::execution::process_runner::ProcessCancellation,
}
impl Pending {
    fn check(&self) -> io::Result<()> {
        if self.live.strong_count() == 0 || self.cancel.is_cancelled() {
            Err(io::Error::other("Attachment save cancelled"))
        } else {
            Ok(())
        }
    }
    fn save(
        &self,
        root: &ScopedFileRoot,
        base: &Path,
        path: &Path,
        bytes: &[u8],
    ) -> io::Result<()> {
        self.check()?;
        same(base, root)?;
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
        let dir = if let Some(p) = parent {
            root.ensure_directory(p)?;
            Some(root.open_directory(p)?)
        } else {
            None
        };
        let name = path
            .file_name()
            .ok_or_else(|| io::Error::other("Missing file name"))?;
        dir.as_ref()
            .unwrap_or(root)
            .write_private_checked(Path::new(name), bytes, true, || {
                same(base, root)?;
                if let (Some(p), Some(dir)) = (parent, &dir)
                    && !dir.same_directory(&root.open_directory(p)?)?
                {
                    return Err(io::Error::other("Destination directory changed"));
                }
                self.check()
            })
    }
}
