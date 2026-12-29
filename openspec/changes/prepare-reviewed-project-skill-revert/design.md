## Context

The project owner can review the before and after text of a saved proposal. The apply operation binds the selected project directory and skill and compares its base before using the existing staged file replacement. A revision can be recovered after interruption using the proposal status and the contents already on disk.

## Decisions

1. Prepare the reversal in the existing authenticated project skill proposal collection. Take the applied proposal identity and the project chat documenting the requested reversal. Reuse the normal owner, project, source chat, file validation, pending limit and duplicate handling. Store the identity of the proposal being reversed with the new proposal. Its replacement content comes from that proposal's saved prior bytes.
2. Require an applied proposal under the current owned local project and require the current skill to match its recorded applied contents. Refuse when a later application or a pending publication supersedes that revision. Keep ordinary pending proposals reviewable and retain the original review record.
3. Recheck the bound project, current file and applied revision when the owner approves. Use the existing staged publication, durability and retry behavior for the exact saved version. An interrupted approved reversal may finish only against its original preconditions or the already-published reversal. Reject a retry if a newer publication intervened.
4. Keep the existing proposal states and decisions. Return the original proposal reference on reversal detail and use the same detail, apply and reject endpoints.

## Verification

Exercise the authenticated project routes through a temporary project fixture. Check exact before and after bytes, explicit approval, project and owner boundaries, unrelated changes, repeated preparation and approval, rejection, changed contents, superseded revisions and recovery after a publication interruption. Inspect the retained review and publication state.

## Stored revision order

Record publication order in the existing apply transaction, after directory sync succeeds. Keep the optional reversal link and publication order in a table attached to existing proposal identities. This preserves existing states and legacy proposal responses. For revisions published before this change, use the stored resolution timestamp when it identifies a single most recent application. Ambiguous history requires another owner-reviewed proposal using the current file as its base.
