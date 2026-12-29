---
name: threads
description: "Create, resume, inspect and stop execution workers, coordinate parallel work and prepare thread pull requests."
---

# Threads

1. Check `jait.catalog` and `tools.search` for `thread.control`. Use `action=list`, `get` and `activities` to identify the right `threadId`, owner, project, current status and unfinished actions. Use Agents for saved profiles and team chat. If access is missing, explain the limitation.
2. For new work, use `action=create` with a nonempty `prompt`. Choose `kind=delivery` for reviewable, resumable work or `kind=delegation` for a single helper turn. Set `start=true` for immediate execution. Use `personaAgentId` only for the intended saved agent. Preserve the authorized working directory, skills, provider and access mode.
3. Use `create_many` for independent tasks with clear file ownership, resource limits and a single integration owner. Workers can share files and builds. Inspect partial results and verify the combined changes.
4. Use `start` with `threadId` and `prompt` to launch a pending thread. Use `send` with the same fields for a follow-up or to resume existing work. Inspect interrupted work before retrying. Avoid duplicating an active turn. `interrupt` ends the current turn and `stop` ends the session. Neither undoes changes.
5. Keep approvals tied to the exact user decision and request. Only use `create_pr` for an authorized delivery thread after checking the diff, target branch and publication scope. Verify status, results and any pull request before reporting completion. Use the returned `destinationLinks` for the affected result.
