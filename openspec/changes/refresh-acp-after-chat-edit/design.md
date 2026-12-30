## Admission and ordering

The restart endpoint authenticates the owner, checks the active chat and waits for any current turn to finish cancelling. Use the existing per-session idle reservation after that wait. It already shares the turn admission lock and wakes queued work when released. A turn claiming the chat first can cause the edit to return the existing streaming conflict. Hold the reservation until the edit transaction has settled and any old provider session is detached.

The accepted operation must settle even if the HTTP caller disconnects during the database write. Give the edit operation ownership of the reservation and keep it through provider detachment before admitting a follow-up. Keep the current database owner, project, message and lifecycle checks inside the transaction. An unsuccessful edit leaves an idle provider eligible for ordinary reuse.

## Provider lifecycle

Use the settings-backed chat factory's local ACP pool and its existing targeted shutdown path. Remove the affected session from the pool and close its transport with the established process cleanup. Other chats keep their existing sessions. A later turn starts a new provider session and sends the corrected history through the standard recovery prompt. Subsequent turns may reuse that new provider session. Keep the journal and the provider account, tool grant and consent checks.

## Verification

Record the provider's session creation, prompts and close requests with a local synthetic ACP process. Run the authenticated restart endpoint between two completed turns and check what the first prompt in the new session contains. Check reuse for an ordinary send, a stale edit and an unrelated owner chat, and verify that an accepted edit cannot race another provider call. Cover a failed write and a detached HTTP caller with a controlled persistence barrier, and inspect targeted teardown and reservation release.
