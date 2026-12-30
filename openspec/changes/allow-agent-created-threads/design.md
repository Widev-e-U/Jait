## Approach

Use the existing `thread.control` creation and start flows for saved-agent callers. Remove the denial based solely on the caller's saved-agent identity. Keep addressed team assignments on the existing team chat path. Agent-created threads are visible through the normal thread lifecycle and may use either existing thread kind.

Use the caller's execution context to preserve owner, agent identity where applicable, project scope, and restrictions on tool access. A request to create or start a thread does not grant tool permissions. The same halt, prompt, provider, and execution checks apply to saved-agent callers.

Exercise child creation through the regular mounted Thread control using the stored scope and consent source format that the scheduler writes. Check the persisted child grant when start is admitted. Remove Thread control from the stored source scope during the same mounted turn and verify that a second request creates no child and never reaches the starter.
