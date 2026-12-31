## Represent the restriction

Use the existing authenticated owner and project authorization to resolve a project file or directory. Persist the source reference and its denial separately from the account's action-level tool disables. Source resolution must use the verified project root and handle equivalent references to the same source. The authorization check uses the resolved source independently of the spelling or alias supplied to a tool. An ordinary account preference save and a provider restart leave the rule in force.

A rule belongs to the account that saved it. Use project and filesystem identity when deciding whether a broader operation could reach the source. When source identity or current policy cannot be verified for an affected operation, refuse before reading or dispatching it. Use the existing rule that project selection and account identity come from the gateway's authenticated execution context. [Account settings](../../../packages/gateway-rust/src/services/users.rs) · [Project authority](../../../packages/gateway-rust/src/runtime/chat_tools.rs#L1763)

An explicit change uses the authenticated account settings boundary and verifies the administrator and current project authority before committing. Resolve the effective root from the owned project and check its local execution ancestry. The submitted path selects a source within that root. Recheck ownership and the source binding after any wait before saving. Keep the standing rule if the project record changes or is removed.

## Enforce where content is read

Use the scoped file boundary for resolved native file reads. Apply the same rule to the underlying file or directory path used by a combined reader, a search candidate, a batch step or automatic context assembly. A broader search can return authorized neighbors after excluding denied material. If the gateway cannot exclude an affected candidate reliably, refuse the affected search. The presence of an old tool list or search index carries no authority for a new read. [Scoped files](../../../packages/gateway-rust/src/security/scoped_file.rs#L131) · [Search filesystem](../../../packages/gateway-rust/src/services/project_search/filesystem.rs) · [Context assembly](../../../packages/gateway-rust/src/runtime/chat_instructions.rs)

### Native file reads

Load the authenticated owner's saved rules when the native registry takes a file request from its queue. Recheck the existing effect authority after the policy read, then carry the rules to the scoped reader. Compare the normalized path and the identity of the opened file before returning bytes. Directory reads also check the source's binding and omit entries they cannot verify. Keep the existing read path for owners with no saved rules. Test policies are inserted into an isolated fixture until the broader execution and administration boundaries are verified.

### Search and instruction files

Bind the current owner rules to the authenticated local root for the search tool, project search and filesystem surface search. Keep the surface's path policy in force. Check the descriptor opened for directory traversal, candidate metadata, file contents and ignore files. Filename searches also check the live source before using an indexed entry. A cached index needs the current authorized root. When current restrictions apply and the search relies on ignore rules, scan the requested root again so an earlier ignore policy cannot authorize a result. Refuse an affected scope if search cannot retain its existing ignore boundaries without reading a restricted control file.

### Automatic instruction files

Project instructions already stored in the gateway database follow the authorized project chain. The gateway owner can also configure a local instruction file. Check its selected path and the opened file against current owner rules before the existing instruction decoder reads bytes. Include equivalent references such as an alternate configured path to the same file. Exclude an optional file that is restricted or whose access cannot be verified. Preserve the owner-only file setting, the bounded decoder, and independently authorized project instructions.

The native prompt, new ACP prompt and native child-agent prompt use the resulting context. The separate execution boundary covers provider processes that read the project directly. Previously supplied text remains subject to Decision 9.

### Secondary file reads

Use current owner rules for native patches and writes that take or verify an edit checkpoint. Check the target before reading text to find a patch match, recording a new checkpoint or verifying an existing one. Refuse an edit that requires a denied read before changing the file. Preserve the existing edit and checkpoint behavior on permitted sources.

Read the current owner rule after resolving the authenticated local project or running filesystem surface. The text, binary preview and download handlers use the descriptor checked against the selected path and file identity. Keep the existing root checks, preview and download size limits, and permitted response formats. A surface opened before the rule still needs the current restriction on its next read.

Use the checked descriptor for project route writes that read or verify a checkpoint, for the current text in file review, and for verification before a single or batch undo. Refuse an affected write or undo before changing the file. If current content is denied, the review response reports the denial and supplies only the owner-authorized saved checkpoint.

For an Outlook upload from a local project, enforce current policy before reading the attachment for the review size and digest. After approval, reopen the same project root under the current policy and keep the descriptor that supplied the bytes. Recheck that descriptor under the latest policy before dispatch, alongside the existing authority and approved digest and account checks. A mailbox attachment saved to a new project file does not use this upload read path. The paired upload uses the separate device execution boundary.

### Local project and surface metadata

Resolve the owner, local project or running surface and its existing path boundary before reading metadata. For an account with named restrictions, use the same scoped file reader used for content reads to check the selected directory or entry and the identity of its opened descriptor. List an allowed directory with the existing names and sort order for entries whose source access can be verified. Treat a restricted entry and an equivalent reference consistently across the project and surface handlers. Preserve the current list and stat path when the account has no rules. [Local routes](../../../packages/gateway-rust/src/routes/project.rs) · [Scoped metadata](../../../packages/gateway-rust/src/security/scoped_file.rs)

### Managed skill sources

The mounted skill scanner reads frontmatter from the same file that supplies turn instructions. A scoped discovery pass must apply the owner's current path and source identity rule before reading that file or using its metadata. The shared discovery cache may still serve callers whose rule allows those sources. A current owner restriction takes precedence over a cached or pinned candidate. Recheck before sending candidates for ranking and again after ranking before opening the selected file. Preserve the existing enabled, role, manual invocation and surface rules. Apply the same restriction to authenticated skill listings and selections that read the live source. [Managed skill mounts](../../../packages/gateway-rust/src/runtime/skills_mount.rs) · [Descriptor-relative skill reader](../../../packages/gateway-rust/src/integrations/skills/mod.rs) · [Authenticated skill routes](../../../packages/gateway-rust/src/routes/skills.rs)

### Local file change notifications

Keep the existing owner, running surface, session, root guard and watch budgets. Check the current owner rule before starting or renewing observation, before an asynchronous scan or event batch can read affected metadata, and before publishing a queued change to the session. Events for removed or renamed entries can lack a live descriptor. A watch can observe aliases of restricted sources even when the saved source path is outside the root. Refuse a recursive watch for an owner with a current restriction while the event stream cannot prove source exclusion. Check before the initial root read, each snapshot or ready native event batch, and again after a notification leaves the socket queue. Keep watches for independently authorized owners available through their existing session scope. [Project watch bridge](../../../packages/gateway-rust/src/runtime/project_watch.rs) · [Watch scans and event batches](../../../packages/gateway-rust/src/services/project_watcher.rs) · [WebSocket delivery](../../../packages/gateway-rust/src/ws.rs)

### Paired filesystem surface reads

The paired filesystem surface uses its existing owner, running surface, session, project root and device checks. Apply the current owner's source rule to listing, file details and text reads before sending a device request. The terminal-chat file protocol carries a scoped path and a current device grant. It cannot prove the identity of the source opened on the device against a saved restriction. Refuse an affected read before device dispatch when exclusion cannot be verified. Recheck at device dispatch after any approval and leave the existing surface and its grants available for an authorized retry. [Paired read transport](../../../packages/gateway-rust/src/routes/project/paired.rs) · [Device request routing](../../../packages/gateway-rust/src/ws/remote_ops.rs)

### Paired agent and direct tools

Folder-aware Chat tools use the terminal project binding. Explicit device tools use the current account and session authority in the direct API and the consented Chat delegate. Both transports deliver through the paired WebSocket writer. Compose the current owner rule with these existing checks at dispatch for tools that can read project files, including file aliases, search, preview, edits that read a source and terminal commands. The device grant limits where execution is authorized. The gateway needs proof that a restricted source is excluded before it can dispatch an affected operation. Preserve authorized calls with verifiable sources and the existing node selection, session, timeout and consent checks. [Folder-aware tools](../../../packages/gateway-rust/src/runtime/chat_settings/terminal_node.rs) · [Direct tool authority](../../../packages/gateway-rust/src/runtime/tools_mount.rs) · [Device review](../../../packages/gateway-rust/src/runtime/chat_terminal/device.rs)

### Paired Outlook uploads

The paired Outlook upload uses a current paired provider grant and a separate filesystem request to read each chunk. Check current owner restrictions when preparing approval. Carry the check to the existing send and response boundary for each chunk after approval. Revalidate the source and account before sending assembled bytes to Outlook. Refuse an upload when the device cannot prove exclusion and keep the existing scope, cancellation and chunk bounds. [Paired Outlook route](../../../packages/gateway-rust/src/runtime/mail_tools/outlook.rs) · [Chunked device reads](../../../packages/gateway-rust/src/ws/filesystem_requests.rs)

### Paired Git inventory and project metadata

Device browsing, project root probes and paired Git inventory send requests through the same authenticated filesystem transport. The legacy inventory fallback sends four separate fixed Git commands through that transport. Their responses cannot prove the identity or exclusion of the underlying sources. After validating the device registration and filesystem grant, check the current owner rule before the writer delivers each request and before the gateway accepts a reply. This includes each command in the legacy fallback.

Keep the existing project-root and node checks. Refuse an affected interactive read with an account-policy reason and no filesystem or Git data. For an automatic root probe, retain the existing unreachable status and leave the project record available. Preserve existing response shapes for authorized requests with verifiable source access. [Filesystem transport](../../../packages/gateway-rust/src/ws/filesystem_requests.rs) · [Git inventory](../../../packages/gateway-rust/src/routes/git_execution.rs) · [Project root probes](../../../packages/gateway-rust/src/routes/projects.rs)

### Git working tree reads

After the existing Git request grants the authenticated owner access to a local repository, apply the current source rules before reading the working tree. Git status, patch and stat commands may inspect live files while identifying changes. The file-diff route also opens individual worktree paths. Apply the rule to the underlying source, including renamed files. Refuse an affected operation before starting a command that cannot prove it excludes the source. When the request only compares saved Git versions and can establish that no required read reaches a restricted source, use the existing Git authority.

Commit-message generation prepares a live patch before it resolves the owner's model. Recheck current policy before sending that patch. If the gateway cannot establish that the patch complies with current rules, refuse the provider request. Preserve the existing authorization and cancellation boundaries. [Git request scope](../../../packages/gateway-rust/src/routes/git_execution.rs) · [Git change reports and commit message](../../../packages/gateway-rust/src/routes/git.rs)

## Enforce before handing off execution

Recheck the rule after approvals or queue waits and before passing an affected operation to a terminal, provider, paired device or delegated worker. A persistent terminal can run arbitrary programs, and some Full Access ACP sessions can run with the provider's sandbox disabled. Permit an affected operation only when the gateway can enforce the rule at the actual execution boundary. Review active managed work that can still reach a newly restricted source. Admission, refusal and cancellation must use the existing owner and session scope. [Terminal execution](../../../packages/gateway-rust/src/runtime/chat_terminal.rs#L269) · [ACP setup](../../../packages/gateway-rust/src/runtime/chat_acp.rs#L922)

### Local agent terminal dispatch

Agent and assigned worker calls can reach the same local terminal runtime through different admission paths. Resolve the saved rule for the current execution owner after the existing approval and queue checks. Apply it before opening a shell for the tool, claiming an existing terminal for a command, or launching a one-shot, sandboxed or elevated process whose access cannot exclude the source. A working directory, a prior approval and a remembered terminal ID cannot prove source exclusion. Recheck after any route-specific wait before writing a command or starting a process. Preserve existing permission checks and the authorized inspect and cancel operations for tracked work. [Agent tool registry](../../../packages/gateway-rust/src/tools/registry_owner.rs) · [Local process branches](../../../packages/gateway-rust/src/runtime/chat_tools.rs) · [Persistent shell admission](../../../packages/gateway-rust/src/runtime/chat_terminal.rs) · [Scheduled agent binding](../../../packages/gateway-rust/src/services/plan_worker/agent.rs)

### Gateway-hosted ACP processes

The Agent Client Protocol (ACP) transport can start a local provider process whose working directory, mounted workspace or host access permits independent reads. Configured permission modes, a project path and a reused provider session carry no proof that an identifiable source is inaccessible. Resolve the saved rule for the authenticated execution owner before starting a process or checking out a reusable session for a local project turn. Apply this boundary when Chat or Threads, a scheduled workflow, repository generation or a voice handoff runs a provider with access to local project sources. For utility sessions, verify whether the actual process boundary excludes those sources.

Recheck the current policy after process setup or other asynchronous preparation and before sending the prompt or continuing the affected provider session. When the rule cannot be enforced, refuse without returning provider output or source metadata. If setup has already allocated a process or lease, revoke its gateway tool access and settle that owner and session's process through the existing lifecycle. Preserve the existing authority checks, approved provider selection and persisted chat or workflow state. Handling other active work before accepting a new rule is a separate admission check. [ACP setup and reuse](../../../packages/gateway-rust/src/runtime/chat_acp.rs) · [Local provider process](../../../packages/gateway-rust/src/providers/acp_provider.rs) · [Account workspace mount](../../../packages/gateway-rust/src/providers/account_process.rs) · [Workflow provider binding](../../../packages/gateway-rust/src/services/plan_worker/agent/acp.rs)

## Verify before making the control available

Start with isolated files and test allowed neighbors, alternate references, changed owner and project authority, scheduled work, held approvals and provider changes. Trace all agent routes that can return file content or hand work to a process that can read it. Enable rule creation only after those routes pass the scenario checks. The user must be able to tell when an affected execution route cannot read under the saved rule.
