## Mode ownership

Store the choice alongside the owning session in gateway-managed data. Validate it in authenticated session creation and persist it in the same transaction. Use that stored choice when the Chat is reopened or its provider changes. Session display and state writes keep their current contracts. A session-row constraint can keep an isolated session private at the storage boundary by rejecting a project sharing flag on that row.

## Read and write boundaries

Bind context access to both the currently authorized caller and the data's source session. Apply the source boundary before history ranking, exact recovery or cross-chat status preview. An isolated caller can use its own session's transcript and evidence. Direct owner reads of that session continue through the existing authorized reopen routes.

Check the source again before project sharing or copying its history into a different session. Apply the same rule to branches, running-turn snapshots and saved tool evidence. The owner can read an isolated session by reopening it.

Keep isolated-source data out of shared memory and project skill evidence. Check both derived writes and retrieval of existing source-bound records. Retain the existing owner, project, device and consent checks at each operation.

## Verification

Record the result of reading an isolated Chat from another Chat owned by the same person, from a saved agent, and from another project member. Exercise exact identities in addition to search terms. Check the effect of owner reopening, provider change, ordinary project sharing and any older gateway that would serve the stored data during a deployment rollback.
