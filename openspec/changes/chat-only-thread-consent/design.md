## Approach

Mark Thread turns at admission. Pass the admitted execution mode to the tool runner and use the same Thread identity to keep ACP turns independent of live Chat access settings.

The Thread grant and current project and tool checks continue to bound execution. A scheduled check inherits autonomous authority only from an eligible durable assignment. Effects with a separate review keep their existing Chat authorization requirement. An approval can only be queued for an active, owned Chat.

Check the existing creator and source Thread records when starting or resuming a child Thread. Keep the creator's owner, persona, project, provider limits and tool scope in effect. Passive Team Chat updates use the existing room-membership and recipient checks.

Ignore legacy permission records when projecting Thread activity.

## Thread execution at the provider boundary

Select the callback handler for each turn before sending the prompt. A Thread answers the provider protocol directly, using only the access already granted to that turn. It never creates a Chat approval event, request ID or pending decision. Paired execution uses the same protocol handler and retains its device restrictions.

The provider sends tool updates and permission callbacks over the same stream. The reader queues them separately. Record the number of preceding session updates on each callback and process those updates before resolving a Thread request. A later update cannot establish an earlier request’s identity.

For restricted self-checks, bind a gateway tool to the live assignment using a qualified tool identity from the provider or the corresponding active tool call in the same session and turn. Never treat arbitrary command arguments as authority. Continue to enforce the project, owner, tool, assignment and effect restrictions at actual dispatch. Reject stale, foreign and unrecognized calls, and never choose a persistent provider permission. Confirm the outcome with successful project tool results in live self-check history.
