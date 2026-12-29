## Current behavior

[The route](../../../packages/gateway-rust/src/routes/chat.rs) allows the next turn to start during summarization. [Reply preparation](../../../packages/gateway-rust/src/runtime/chat_completion.rs) checks the queue and goal first. Its final write checks only ownership and deletion, outside a transaction. The direct-profile check controls the model call but does not suppress the ordinary alert for team assignments.

## Design

Carry the durable chat turn ID from the [turn store](../../../packages/gateway-rust/src/runtime/chat_store.rs) into the success path. Use the existing owner and session lifecycle records to establish that the reply is still the latest finished turn. A later started, interrupted or finished turn supersedes the older reply. Do not compare timestamps or rely on completion order.

Before invoking any optional summary model, require an eligible ordinary reply. Exclude handoffs and assigned work. Use the fallible team lookup and the current chat metadata. Preserve the running and changed goal exclusions, the existing ordinary queue parser and the parked steering exception. Keep background terminal follow-ups silent. Leave the existing summary provider choice unchanged.

During the final database write, recheck chat ownership, project binding, deletion, turn identity, goal, queue and team status within one write transaction. Commit only the existing read identity. Publish the selected reply through the existing owner socket and mobile paths after commit. A failed or ambiguous lookup leaves the saved notification alone. Do not hold a database transaction while calling the model or sending an alert.

## Verification

Use the binary route to check an ordinary reply, mixed and parked queues, goal changes, and an assigned session. Hold a result between selection and commit to test a newer turn, a changed owner, project or goal, team assignment, deletion, failed lookup and newly queued work. Verify the saved read identity and the absence of stale publication. Inspect the provider boundary and the transaction lifetime.
