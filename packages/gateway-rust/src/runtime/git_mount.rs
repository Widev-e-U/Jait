//! Authority for the `/api/git/*` routes in the composed gateway.
//!
//! A request is granted only for the exact root of a project the caller owns. Commands are limited
//! to local Git operations plus fetch, pull and push of an explicitly named https remote; hooks,
//! fsmonitor and ssh commands are switched off through `GIT_CONFIG_*` and repository discovery
//! cannot leave the root. A network command runs only while the owner holds an unexpired
//! per-destination grant (see `git_network`); worktrees and global config writes are refused, so
//! those routes answer with the denial instead of acting.
use super::git_network as network;
use crate::{
    execution::process_runner::{ProcessCancellation, ProcessPool, ProcessRequest},
    routes::{
        auth::AuthState,
        git::{
            GitAuthority, GitAuthorizationRequest, GitCommandAuthority, GitCommandRequest,
            GitGrant, INVENTORY_REF_ARGS, INVENTORY_ROOT_ARGS, INVENTORY_WORKTREE_ARGS,
            parse_inventory, valid_local_branch_name,
        },
    },
    services::projects::{ProjectService, local_execution_allowed},
};
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const IDENTITY_KEYS: [&str; 2] = ["user.name", "user.email"];

pub fn git_authority(
    auth: &AuthState,
    network: Option<Arc<network::NetworkGuard>>,
) -> GitAuthority {
    let auth = auth.clone();
    Arc::new(move |request: GitAuthorizationRequest, _| {
        let auth = auth.clone();
        let network = network.clone();
        Box::pin(async move {
            let cwd = request
                .body
                .get("cwd")
                .and_then(|v| v.as_str())
                .map(PathBuf::from)
                .ok_or("Missing cwd")?;
            let owner = request.owner.clone();
            let roots = auth
                .with_database(move |db| {
                    let service = ProjectService::new(db);
                    let projects = service.list(Some("active"), Some(&owner), None)?;
                    let mut roots = Vec::new();
                    for project in &projects {
                        if local_execution_allowed(db, &owner, Some(&project.id))?
                            && let Some(root) =
                                service.effective_root_for_record(Some(project), Some(&owner))?
                        {
                            roots.push(root);
                        }
                    }
                    Ok(roots)
                })
                .await
                .map_err(|_| "Project lookup failed".to_owned())?;
            let wanted = cwd
                .canonicalize()
                .map_err(|_| "Git root is unavailable".to_owned())?;
            let root = roots
                .iter()
                .filter_map(|r| Path::new(r).canonicalize().ok())
                .find(|r| *r == wanted)
                .ok_or("Git root is not one of your projects")?;
            Ok(GitGrant {
                owner: request.owner,
                command_authority: command_authority(root.clone(), network),
                root,
                allow_worktree_reads: true,
            })
        })
    })
}

/// The paired primary authorizes the exact project root. Only these fixed reads are
/// exposed on the device, with no repository discovery or caller-supplied arguments.
pub(super) async fn read_device_inventory(
    pool: &ProcessPool,
    cwd: PathBuf,
) -> Result<serde_json::Value, &'static str> {
    let git = find_git().ok_or("git is not installed")?;
    let mut environment = git_environment(&cwd, HashMap::new(), &[]);
    environment.insert(
        "GIT_DIR".into(),
        cwd.join(".git").to_string_lossy().into_owned(),
    );
    environment.insert("GIT_WORK_TREE".into(), cwd.to_string_lossy().into_owned());
    environment.insert("GIT_ALLOW_PROTOCOL".into(), String::new());
    let read = |args: &[&str]| {
        let request = ProcessRequest {
            argv: std::iter::once(git.to_string_lossy().into_owned())
                .chain(args.iter().map(|arg| (*arg).into()))
                .collect(),
            cwd: cwd.clone(),
            environment: environment.clone(),
            input: None,
            timeout: Duration::from_secs(2),
            output_limit: 512 * 1024,
        };
        async move {
            let result = pool
                .run_captured_revalidated(request, ProcessCancellation::default(), &|request| {
                    validate_device_git_root(&request.cwd)
                })
                .await
                .map_err(|_| "Git directory is unavailable or outside the device project root")?;
            if result.exit_code != Some(0)
                || result.truncated
                || result.timed_out
                || result.cancelled
            {
                return Err("Unable to read repository inventory on the device");
            }
            Ok(String::from_utf8_lossy(&result.stdout).into_owned())
        }
    };
    let root = read(INVENTORY_ROOT_ARGS).await?;
    let refs = read(INVENTORY_REF_ARGS).await?;
    let worktrees = read(INVENTORY_WORKTREE_ARGS).await?;
    Ok(parse_inventory(&root, &refs, &worktrees))
}

fn validate_device_git_root(cwd: &Path) -> io::Result<()> {
    let git = cwd.join(".git");
    if cwd.is_absolute()
        && same_device_path(cwd, &cwd.canonicalize()?)
        && fs::symlink_metadata(&git)?.is_dir()
        && fs::symlink_metadata(git.join("commondir"))
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
    {
        Ok(())
    } else {
        Err(io::Error::other(
            "Git directory is not inside the device project",
        ))
    }
}

#[cfg(not(windows))]
fn same_device_path(requested: &Path, canonical: &Path) -> bool {
    requested == canonical
}

#[cfg(windows)]
fn same_device_path(requested: &Path, canonical: &Path) -> bool {
    // Windows canonical paths use the verbatim prefix, which stored drive and UNC paths lack.
    fn comparison_key(path: &Path) -> String {
        let path = path.to_string_lossy().replace('/', "\\");
        if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{unc}").to_lowercase()
        } else {
            path.strip_prefix(r"\\?\").unwrap_or(&path).to_lowercase()
        }
    }
    comparison_key(requested) == comparison_key(canonical)
}

/// Arguments that make Git run another program or read outside the repository.
fn dangerous(arg: &str) -> bool {
    matches!(arg, "-c" | "-C")
        || [
            "--output",
            "--exec",
            "--upload-pack",
            "--receive-pack",
            "--ext-diff",
            "--no-index",
            "--git-dir",
            "--work-tree",
            "--config-env",
        ]
        .iter()
        .any(|p| arg == *p || arg.starts_with(&format!("{p}=")))
}

fn permitted(arguments: &[String]) -> Result<(), &'static str> {
    let Some(subcommand) = arguments.first().map(String::as_str) else {
        return Err("Empty git command");
    };
    if arguments.iter().any(|a| dangerous(a)) {
        return Err("Git option is not authorized");
    }
    let rest: Vec<&str> = arguments[1..].iter().map(String::as_str).collect();
    match subcommand {
        "rev-parse" | "rev-list" | "merge-base" | "for-each-ref" | "status" | "show" | "diff"
        | "symbolic-ref" | "branch" | "add" | "reset" | "checkout" | "init" => Ok(()),
        "switch" => match rest.as_slice() {
            ["--no-guess", "--", branch] if valid_local_branch_name(branch) => Ok(()),
            _ => Err("Git switch arguments are not authorized"),
        },
        "rebase" => match rest.as_slice() {
            ["--abort"] => Ok(()),
            [target] if !target.is_empty() && !target.starts_with('-') => Ok(()),
            _ => Err("Git rebase option is not authorized"),
        },
        // Local commit with a message only; hooks are disabled by the command environment.
        "commit" => match rest.as_slice() {
            ["-m", _] => Ok(()),
            _ => Err("Git commit option is not authorized"),
        },
        "remote" => match rest.as_slice() {
            [] | ["get-url", _] => Ok(()),
            _ => Err("Remote changes are not authorized"),
        },
        "config" => match rest.as_slice() {
            // identity reads/writes, local or (read-only) global
            [key] | ["--global", key] if IDENTITY_KEYS.contains(key) => Ok(()),
            [key, _] if IDENTITY_KEYS.contains(key) => Ok(()),
            ["--default", "", "--get", key]
                if key.starts_with("branch.") && key.ends_with(".remote") =>
            {
                Ok(())
            }
            _ => Err("Git config change is not authorized"),
        },
        _ => Err("Git command is not authorized"),
    }
}

pub(super) fn find_git() -> Option<PathBuf> {
    find_program("git")
}

fn find_program(name: &str) -> Option<PathBuf> {
    // Mirror execvp: when PATH is unset, search the OS default path instead of
    // giving up. A gateway launched with a scrubbed environment (service
    // managers, test binaries) still has to find git/gh.
    match std::env::var_os("PATH") {
        Some(paths) => std::env::split_paths(&paths)
            .map(|dir| dir.join(name))
            .find(|p| p.is_file()),
        None => ["/usr/local/bin", "/usr/bin", "/bin"]
            .into_iter()
            .map(PathBuf::from)
            .map(|dir| dir.join(name))
            .find(|p| p.is_file()),
    }
}

fn gh_slug(part: &str) -> bool {
    !part.is_empty()
        && part.len() <= 255
        && part != "."
        && part != ".."
        && !part.starts_with('-')
        && part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// `github.com/<owner>/<repo>`, the only repository spelling the forge session produces.
pub(super) fn gh_target(target: &str) -> bool {
    let parts: Vec<&str> = target.split('/').collect();
    matches!(parts.as_slice(), ["github.com", owner, repo] if gh_slug(owner) && gh_slug(repo))
}

/// Whether `gh` may run these arguments: `Some(true)` when it contacts GitHub, `Some(false)`
/// for a local-only call, `None` when the shape is not one the forge session issues. Pull
/// request creation is deliberately absent: it is an outward write that has no consent yet.
fn gh_permitted(arguments: &[String]) -> Option<bool> {
    let rest: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match rest.as_slice() {
        ["--version"] => Some(false),
        ["api", "--hostname", "github.com", "user"] => Some(true),
        ["repo", "view", target, "--json", "defaultBranchRef"] if gh_target(target) => Some(true),
        [
            "pr",
            "list",
            "--repo",
            target,
            "--head",
            head,
            "--state",
            "all",
            "--limit",
            "100",
            "--json",
            "number,url,title,state,baseRefName,headRefName",
        ] if gh_target(target) && !head.starts_with('-') => Some(true),
        [
            "pr",
            "list",
            "--repo",
            target,
            "--state",
            "open" | "closed" | "merged" | "all",
            "--limit",
            limit,
            "--json",
            crate::services::github_pull_requests::LIST_FIELDS,
        ] if gh_target(target) && limit.parse::<u16>().is_ok_and(|n| (1..=100).contains(&n)) => {
            Some(true)
        }
        [
            "pr",
            "view",
            number,
            "--repo",
            target,
            "--json",
            crate::services::github_pull_requests::DETAIL_FIELDS,
        ]
        | ["pr", "diff", number, "--repo", target, "--patch"]
            if gh_target(target)
                && !number.is_empty()
                && number.bytes().all(|b| b.is_ascii_digit()) =>
        {
            Some(true)
        }
        [
            "pr",
            "view",
            number,
            "--repo",
            target,
            "--json",
            fields @ ("statusCheckRollup" | "changedFiles,additions,deletions"),
        ] if gh_target(target)
            && !fields.is_empty()
            && !number.is_empty()
            && number.bytes().all(|b| b.is_ascii_digit()) =>
        {
            Some(true)
        }
        _ => None,
    }
}

/// Environment keys the forge session sets for `gh`; anything else is refused.
const GH_ENVIRONMENT: [&str; 6] = [
    "GH_HOST",
    "GH_PROMPT_DISABLED",
    "GH_PAGER",
    "PAGER",
    "GIT_TERMINAL_PROMPT",
    "GH_TOKEN",
];

fn gh_pr_create_permitted(request: &GitCommandRequest) -> Option<&str> {
    let rest: Vec<&str> = request.arguments.iter().map(String::as_str).collect();
    let safe_arg = |value: &str| {
        !value.is_empty()
            && value.len() <= 512
            && !value.starts_with('-')
            && !value.contains(['\0', '\r', '\n'])
    };
    match rest.as_slice() {
        [
            "pr",
            "create",
            "--repo",
            target,
            "--base",
            base,
            "--head",
            head,
            title_arg,
            "--body-file",
            "-",
        ] => {
            let title = title_arg.strip_prefix("--title=")?;
            if gh_target(target)
                && request.operation == format!("forge.github.create-pr:{target}")
                && safe_arg(base)
                && safe_arg(head)
                && !title.trim().is_empty()
                && title.len() <= 4096
                && !title.contains('\0')
                && request
                    .input
                    .as_ref()
                    .is_some_and(|body| body.len() <= 1024 * 1024 && !body.contains(&0))
            {
                Some(*target)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn gh_request(
    root: &Path,
    request: GitCommandRequest,
    network: Option<&Arc<network::NetworkGuard>>,
    scope: &str,
) -> Result<ProcessRequest, String> {
    if let Some(target) = gh_pr_create_permitted(&request) {
        let create_scope = network::pr_scope(network::PR_CREATE_OPERATION, target);
        return gh_process_request(root, request, network, &create_scope, true);
    }
    let contacts_github =
        gh_permitted(&request.arguments).ok_or("GitHub command is not authorized")?;
    if request.input.is_some() {
        return Err("GitHub command is not authorized".into());
    }
    gh_process_request(root, request, network, scope, contacts_github)
}

fn gh_process_request(
    root: &Path,
    request: GitCommandRequest,
    network: Option<&Arc<network::NetworkGuard>>,
    scope: &str,
    contacts_github: bool,
) -> Result<ProcessRequest, String> {
    if request.environment.get("GH_HOST").map(String::as_str) != Some("github.com")
        || request
            .environment
            .keys()
            .any(|key| !GH_ENVIRONMENT.contains(&key.as_str()))
    {
        return Err("GitHub command is not authorized".into());
    }
    if contacts_github {
        let guard = network.ok_or("Network operations are not authorized")?;
        if !guard.permits(&request.owner, root, scope, &network::forge_destination()) {
            return Err("Network access to github.com:443 is not approved for this project".into());
        }
    }
    let gh = find_program("gh").ok_or("gh is not installed")?;
    let mut environment = request.environment;
    for key in ["PATH", "HOME", "LANG", "LC_ALL", "USER"] {
        if let Ok(value) = std::env::var(key) {
            environment.insert(key.into(), value);
        }
    }
    environment.insert("GH_NO_UPDATE_NOTIFIER".into(), "1".into());
    Ok(ProcessRequest {
        argv: [vec![gh.to_string_lossy().into_owned()], request.arguments].concat(),
        cwd: request.cwd,
        environment,
        input: request.input,
        timeout: Duration::from_secs(30),
        output_limit: 512 * 1024,
    })
}

/// The environment every Git child gets: no inherited config beyond the user's own, no
/// hooks, fsmonitor, ssh command or prompts, and discovery capped at the project root.
/// `extra_config` pins further `-c` style values (highest precedence).
pub(crate) fn git_environment(
    root: &Path,
    mut environment: HashMap<String, String>,
    extra_config: &[(&str, &str)],
) -> HashMap<String, String> {
    for key in ["PATH", "HOME", "LANG", "LC_ALL", "USER"] {
        if let Ok(value) = std::env::var(key) {
            environment.insert(key.into(), value);
        }
    }
    environment.insert("GIT_TERMINAL_PROMPT".into(), "0".into());
    if let Some(parent) = root.parent() {
        environment.insert(
            "GIT_CEILING_DIRECTORIES".into(),
            parent.to_string_lossy().into_owned(),
        );
    }
    // Patch output must pass `--no-ext-diff`: git would run an empty `diff.external` as a program.
    let config = [
        ("core.hooksPath", "/dev/null"),
        ("core.fsmonitor", "false"),
        ("core.sshCommand", "false"),
        ("core.pager", "cat"),
        ("diff.external", ""),
    ];
    let config = config.iter().chain(extra_config);
    let mut count = 0;
    for (i, (key, value)) in config.enumerate() {
        environment.insert(format!("GIT_CONFIG_KEY_{i}"), (*key).into());
        environment.insert(format!("GIT_CONFIG_VALUE_{i}"), (*value).into());
        count = i + 1;
    }
    environment.insert("GIT_CONFIG_COUNT".into(), count.to_string());
    environment
}

/// Network commands the routes may run, always with an explicit remote name so the
/// destination that was consented to is the one contacted. Returns `(operation, remote)`.
fn network_command(arguments: &[String]) -> Option<(&'static str, &str)> {
    let rest: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let safe_branch = |branch: &str| {
        !branch.is_empty()
            && branch.len() <= 255
            && !branch.starts_with('-')
            && !branch.contains(['\0', '\r', '\n', ' ', '\t'])
    };
    match rest.as_slice() {
        ["fetch", "--prune", remote] if network::valid_remote(remote) => Some(("fetch", remote)),
        ["fetch", remote, branch] if network::valid_remote(remote) && safe_branch(branch) => {
            Some(("fetch", remote))
        }
        ["pull", "--ff-only", remote] if network::valid_remote(remote) => Some(("fetch", remote)),
        ["pull", "--rebase", "--autostash", remote, branch]
            if network::valid_remote(remote) && safe_branch(branch) =>
        {
            Some(("fetch", remote))
        }
        ["push", remote] if network::valid_remote(remote) => Some(("push", remote)),
        ["push", "--no-verify", remote, branch]
            if network::valid_remote(remote) && safe_branch(branch) =>
        {
            Some(("push", remote))
        }
        ["push", "--no-verify", "--force-with-lease", remote, branch]
            if network::valid_remote(remote) && safe_branch(branch) =>
        {
            Some(("push", remote))
        }
        ["push", "--no-verify", "--set-upstream", remote, branch]
            if network::valid_remote(remote) && safe_branch(branch) =>
        {
            Some(("push", remote))
        }
        _ => None,
    }
}

pub(super) fn pull_request_authority(
    state_dir: PathBuf,
    network: Arc<network::NetworkGuard>,
) -> GitAuthority {
    Arc::new(move |request, cancel| {
        let state_dir = state_dir.clone();
        let network = network.clone();
        Box::pin(async move {
            let target = request
                .body
                .get("repository")
                .and_then(|v| v.as_str())
                .filter(|target| gh_target(target))
                .ok_or("A GitHub repository is required")?;
            if !network::PR_OPERATIONS.contains(&request.operation.as_str())
                || cancel.is_cancelled()
            {
                return Err("GitHub pull request operation is unavailable".into());
            }
            let root = state_dir
                .canonicalize()
                .map_err(|_| "GitHub execution directory is unavailable")?;
            let target = target.to_owned();
            let operation = request.operation;
            let scope = network::pr_scope(&operation, &target);
            let owner = request.owner.clone();
            let cwd = root.clone();
            let command_authority: GitCommandAuthority = Arc::new(move |command, cancel| {
                let root = cwd.clone();
                let network = network.clone();
                let scope = scope.clone();
                let target = target.clone();
                let owner = owner.clone();
                let operation = operation.clone();
                Box::pin(async move {
                    let args: Vec<_> = command.arguments.iter().map(String::as_str).collect();
                    use crate::services::github_pull_requests::{DETAIL_FIELDS, LIST_FIELDS};
                    let matches_target = match args.as_slice() {
                        [
                            "pr",
                            "list",
                            "--repo",
                            repo,
                            "--state",
                            _,
                            "--limit",
                            _,
                            "--json",
                            LIST_FIELDS,
                        ]
                        | ["pr", "view", _, "--repo", repo, "--json", DETAIL_FIELDS]
                        | ["pr", "diff", _, "--repo", repo, "--patch"] => *repo == target,
                        _ => false,
                    };
                    let read = operation == network::PR_READ_OPERATION;
                    let conflict = operation == network::PR_CONFLICT_OPERATION;
                    if conflict && command.program == "git" {
                        let workspaces_root = root.join("conflict-workspaces");
                        let cwd_ok = command.cwd.is_absolute()
                            && command.cwd.parent() == Some(workspaces_root.as_path())
                            && !command.cwd.components().any(|c| {
                                matches!(
                                    c,
                                    std::path::Component::ParentDir | std::path::Component::CurDir
                                )
                            })
                            && std::fs::symlink_metadata(&command.cwd)
                                .is_ok_and(|meta| meta.is_dir());
                        if !cwd_ok
                            || command.owner != owner
                            || command.input.is_some()
                            || !command.operation.starts_with("forge.github.conflict.")
                            || cancel.is_cancelled()
                        {
                            return Err("GitHub pull request command is not authorized".into());
                        }
                        if !network.permits(&owner, &root, &scope, &network::forge_destination()) {
                            return Err(
                                "Network access to github.com:443 is not approved for this project"
                                    .into(),
                            );
                        }
                        let git = find_git().ok_or("git is not installed")?;
                        let mut environment = command.environment;
                        for key in ["PATH", "HOME", "LANG", "USER"] {
                            if let Ok(value) = std::env::var(key) {
                                environment.entry(key.into()).or_insert(value);
                            }
                        }
                        return Ok(ProcessRequest {
                            argv: [vec![git.to_string_lossy().into_owned()], command.arguments]
                                .concat(),
                            cwd: command.cwd,
                            environment,
                            input: None,
                            timeout: Duration::from_secs(60),
                            output_limit: 4 * 1024 * 1024,
                        });
                    }
                    let allowed = if read {
                        matches_target
                    } else if conflict {
                        matches!(
                            args.as_slice(),
                            [
                                "pr",
                                "view",
                                number,
                                "--repo",
                                repo,
                                "--json",
                                "number,url,state,baseRefName,headRefName,baseRefOid,headRefOid,headRepository",
                            ] if *repo == target
                                && number.bytes().all(|b| b.is_ascii_digit())
                                && number.parse::<u64>().is_ok_and(|n| n > 0)
                        ) && command.input.is_none()
                    } else {
                        let ["pr", action, number, "--repo", repo, options @ ..] = args.as_slice()
                        else {
                            return Err("GitHub pull request command is not authorized".into());
                        };
                        *repo == target
                            && number.bytes().all(|b| b.is_ascii_digit())
                            && number.parse::<u64>().is_ok_and(|number| number > 0)
                            && pr_write_allowed(
                                &operation,
                                action,
                                options,
                                command.input.as_deref(),
                            )
                    };
                    if !allowed
                        || command.program != "gh"
                        || command.cwd != root
                        || command.owner != owner
                        || cancel.is_cancelled()
                    {
                        return Err("GitHub pull request command is not authorized".into());
                    }
                    let mut process = if read {
                        gh_request(&root, command, Some(&network), &scope)?
                    } else {
                        gh_process_request(&root, command, Some(&network), &scope, true)?
                    };
                    process.environment.insert(
                        "GIT_CEILING_DIRECTORIES".into(),
                        root.to_string_lossy().into_owned(),
                    );
                    Ok(process)
                })
            });
            Ok(GitGrant {
                owner: request.owner,
                root,
                command_authority,
                allow_worktree_reads: false,
            })
        })
    })
}

fn pr_write_allowed(operation: &str, action: &str, options: &[&str], input: Option<&[u8]>) -> bool {
    use network::{
        PR_COMMENT_OPERATION, PR_EDIT_OPERATION, PR_MERGE_OPERATION, PR_REVIEW_OPERATION,
    };

    let body = input.is_some_and(|body| body.len() <= 1024 * 1024);
    let title = |arg: &str| {
        arg.strip_prefix("--title=")
            .is_some_and(|value| !value.trim().is_empty() && value.len() <= 4096)
    };
    match (operation, action, options) {
        (PR_COMMENT_OPERATION, "comment", ["--body-file", "-"]) => body,
        (PR_REVIEW_OPERATION, "review", ["--approve" | "--request-changes" | "--comment"]) => {
            input.is_none()
        }
        (
            PR_REVIEW_OPERATION,
            "review",
            [
                "--approve" | "--request-changes" | "--comment",
                "--body-file",
                "-",
            ],
        ) => body,
        (PR_EDIT_OPERATION, "edit", [arg]) => title(arg) && input.is_none(),
        (PR_EDIT_OPERATION, "edit", ["--body-file", "-"]) => body,
        (PR_EDIT_OPERATION, "edit", [arg, "--body-file", "-"]) => title(arg) && body,
        (PR_EDIT_OPERATION, "close" | "reopen", []) => input.is_none(),
        (
            PR_MERGE_OPERATION,
            "merge",
            ["--merge" | "--squash" | "--rebase"]
            | ["--merge" | "--squash" | "--rebase", "--delete-branch"],
        ) => input.is_none(),
        _ => false,
    }
}

/// Validates a safe sibling worktree command scoped strictly to `root`'s parent directory.
fn worktree_permitted(root: &Path, arguments: &[String]) -> Result<(), &'static str> {
    if arguments.iter().any(|a| dangerous(a)) {
        return Err("Git option is not authorized");
    }
    if arguments == ["worktree", "list", "--porcelain", "-z"] {
        return Ok(());
    }
    let Some(parent) = root.parent() else {
        return Err("Worktree parent directory is unavailable");
    };
    let Some(repo_name) = root.file_name().and_then(|n| n.to_str()) else {
        return Err("Worktree repository name is unavailable");
    };
    let rest: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let safe_branch = |branch: &str| {
        !branch.is_empty()
            && branch.len() <= 200
            && !branch.starts_with('-')
            && !branch.contains("..")
            && !branch.contains(['/', '\\', '\0', '\r', '\n', ' ', '\t'])
    };
    let safe_ref = |branch: &str| {
        !branch.is_empty()
            && branch.len() <= 200
            && !branch.starts_with('-')
            && !branch.contains("..")
            && !branch.contains(['\\', '\0', '\r', '\n', ' ', '\t'])
    };
    match rest.as_slice() {
        ["worktree", "add", "-b", new_branch, target, base_branch]
            if safe_branch(new_branch) && safe_ref(base_branch) =>
        {
            let expected = parent.join(format!("{repo_name}-{new_branch}"));
            if Path::new(target) != expected || expected == root {
                return Err("Worktree target must be a direct sibling of the project root");
            }
            Ok(())
        }
        ["worktree", "remove", "--force", target] => {
            let target_path = Path::new(target);
            let name = target_path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("Invalid worktree target")?;
            let prefix = format!("{repo_name}-");
            if !name.starts_with(&prefix)
                || name.len() <= prefix.len()
                || target_path.parent() != Some(parent)
                || target_path == root
                || target_path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err("Worktree target must be a direct sibling of the project root");
            }
            Ok(())
        }
        ["worktree", "prune"] => Ok(()),
        _ => Err("Git command is not authorized"),
    }
}

fn command_authority(
    root: PathBuf,
    network: Option<Arc<network::NetworkGuard>>,
) -> GitCommandAuthority {
    Arc::new(move |request: GitCommandRequest, _| {
        let root = root.clone();
        let network = network.clone();
        Box::pin(async move {
            if request.program == "gh" && request.cwd == root {
                return gh_request(&root, request, network.as_ref(), network::FORGE_OPERATION);
            }
            if request.program != "git" || request.cwd != root {
                return Err("Git command is not authorized for this directory".into());
            }
            // `.git` must be a real directory (or not exist yet): a gitfile can point anywhere.
            match std::fs::symlink_metadata(root.join(".git")) {
                Ok(m) if m.is_dir() => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                _ => return Err("Git directory is not inside the project".into()),
            }
            let mut extra_owned: Vec<(String, String)> = Vec::new();
            let mut extra: Vec<(&str, &str)> = Vec::new();
            let mut protocols = None;
            if request
                .arguments
                .first()
                .is_some_and(|a| matches!(a.as_str(), "fetch" | "pull" | "push"))
            {
                if request.arguments.iter().any(|a| dangerous(a)) {
                    return Err("Git option is not authorized".into());
                }
                let (operation, remote) = network_command(&request.arguments)
                    .ok_or("Git network command is not authorized")?;
                let guard = network
                    .as_ref()
                    .ok_or("Network Git operations are not authorized")?;
                let destination =
                    network::resolve_destination(&root, remote, operation == "push").await?;
                if !guard.permits(&request.owner, &root, operation, &destination) {
                    return Err(format!(
                        "Network access to {}:{} is not approved for this project",
                        destination.host, destination.port
                    ));
                }
                extra_owned.extend(
                    network::PINNED_CONFIG
                        .iter()
                        .map(|(key, value)| (key.to_string(), value.to_string())),
                );
                // Carry caller-scoped credential config (e.g. a minted App
                // token's http.extraHeader) after the pinned entries;
                // `git_environment` rebuilds GIT_CONFIG_* from its own list,
                // so request-supplied entries would otherwise be clobbered.
                let mut indexed: Vec<(usize, String, String)> = Vec::new();
                for (key, value) in &request.environment {
                    if let Some(index) = key.strip_prefix("GIT_CONFIG_KEY_")
                        && let Ok(index) = index.parse::<usize>()
                        && let Some(config_value) = request
                            .environment
                            .get(&format!("GIT_CONFIG_VALUE_{index}"))
                    {
                        indexed.push((index, value.clone(), config_value.clone()));
                    }
                }
                indexed.sort();
                extra_owned.extend(indexed.into_iter().map(|(_, key, value)| (key, value)));
                extra = extra_owned
                    .iter()
                    .map(|(key, value)| (key.as_str(), value.as_str()))
                    .collect();
                protocols = Some("https");
            } else if request.arguments.first().map(String::as_str) == Some("worktree") {
                worktree_permitted(&root, &request.arguments)?;
            } else {
                permitted(&request.arguments)?;
            }
            let git = find_git().ok_or("git is not installed")?;
            let mut environment = git_environment(&root, request.environment.clone(), &extra);
            if let Some(protocols) = protocols {
                environment.insert("GIT_ALLOW_PROTOCOL".into(), protocols.into());
            }
            Ok(ProcessRequest {
                argv: [vec![git.to_string_lossy().into_owned()], request.arguments].concat(),
                cwd: request.cwd,
                environment,
                input: request.input,
                timeout: Duration::from_secs(30),
                output_limit: 512 * 1024,
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{gh_permitted, permitted};
    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).into()).collect()
    }

    #[test]
    fn gh_runs_only_the_forge_sessions_read_shapes_for_github_com() {
        let target = "github.com/octo/repo";
        assert_eq!(gh_permitted(&args(&["--version"])), Some(false));
        for network in [
            args(&["api", "--hostname", "github.com", "user"]),
            args(&["repo", "view", target, "--json", "defaultBranchRef"]),
            args(&[
                "pr",
                "view",
                "12",
                "--repo",
                target,
                "--json",
                "statusCheckRollup",
            ]),
            args(&[
                "pr",
                "list",
                "--repo",
                target,
                "--head",
                "feature/x",
                "--state",
                "all",
                "--limit",
                "100",
                "--json",
                "number,url,title,state,baseRefName,headRefName",
            ]),
        ] {
            assert_eq!(gh_permitted(&network), Some(true), "{network:?}");
        }
        for denied in [
            // writes, other hosts, free-form API paths and option injection are all refused
            args(&[
                "pr",
                "create",
                "--repo",
                target,
                "--title=x",
                "--body-file",
                "-",
            ]),
            args(&["api", "--hostname", "evil.example", "user"]),
            args(&["api", "repos/octo/repo", "--method", "DELETE"]),
            args(&["auth", "login", "--with-token"]),
            args(&[
                "pr",
                "view",
                "12",
                "--repo",
                "evil.example/octo/repo",
                "--json",
                "statusCheckRollup",
            ]),
            args(&[
                "pr",
                "view",
                "-1",
                "--repo",
                target,
                "--json",
                "statusCheckRollup",
            ]),
            args(&[
                "pr",
                "view",
                "12",
                "--repo",
                "github.com/-x/repo",
                "--json",
                "statusCheckRollup",
            ]),
            args(&["pr", "view", "12", "--repo", target, "--json", "body"]),
            args(&[
                "pr",
                "list",
                "--repo",
                target,
                "--head",
                "--web",
                "--state",
                "all",
                "--limit",
                "100",
                "--json",
                "number,url,title,state,baseRefName,headRefName",
            ]),
            args(&["--version", "--help"]),
        ] {
            assert_eq!(gh_permitted(&denied), None, "{denied:?}");
        }
    }

    #[test]
    fn network_worktree_global_writes_and_option_injection_are_refused() {
        for denied in [
            &["fetch", "--prune"][..],
            &["pull", "--ff-only"],
            &["push"],
            &["worktree", "remove", "x"],
            &["switch", "-c", "feature/local"],
            &["switch", "--no-guess", "--", "-invalid"],
            &["switch", "--no-guess", "--", "feature/local", "extra"],
            &["config", "--global", "user.name", "x"],
            &["config", "core.hooksPath", "/tmp"],
            &["config", "alias.x", "!sh"],
            &["remote", "add", "x", "y"],
            &["diff", "--ext-diff"],
            &["show", "--output=/tmp/x", "HEAD"],
            &["-c", "core.pager=x", "status"],
        ] {
            assert!(permitted(&args(denied)).is_err(), "{denied:?}");
        }
        for ok in [
            &["status", "--porcelain"][..],
            &["config", "user.name", "A"],
            &["config", "--global", "user.email"],
            &["remote", "get-url", "origin"],
            &["checkout", "-b", "x"],
            &["switch", "--no-guess", "--", "feature/local"],
        ] {
            assert!(permitted(&args(ok)).is_ok(), "{ok:?}");
        }
    }
}
