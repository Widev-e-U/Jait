## Decision

Reuse the worker's saved assignment and handoff authority checks during the provider request at a bounded interval. A missing or changed assignment, changed authority, cancellation, or failed state check ends the request. Reuse the same checks inside the existing transaction before saving to close the race between the last in-flight check and the write.

Use independent room hierarchies for stale and normal test cases. The provider stub should wait until the test changes the saved persona and make cancellation observable without sending a reply. The binary test must still verify that a current assignment can finish.

## Scope

Projectless team work uses a private completion without tools or project access. This change uses that existing delivery path and its existing lifecycle handling.
