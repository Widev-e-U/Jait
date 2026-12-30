# Queued team goal follow-up verification

Execution `30617316-ecfd-42ff-a89d-385efe120fa1` on terminal `term-01a2c55f-558c-74fb-bd35-032348b343ba` passed strict validation before the delivery guard changed.

The [automatic follow-up producer](../../../packages/gateway-rust/src/routes/team_coordination.rs) creates a key using the goal revision and ordered milestone status and owner values. The [archived producer](../../../packages/gateway/src/services/team-chat.ts) uses the same key and eligible milestone list. The [delivery lookup](../../../packages/gateway-rust/src/routes/team_execution.rs) now checks those fields and the current eligible workers using the owned room roster during claim, preparation and admission. The guard applies to the automatic coordinator message. Existing owner, profile, project, halt and inherited consent checks remain part of admission. The recorded goal check still applies to recorded deliveries when used for historical coordination.

The guard uses the milestone state supplied by the existing room record. Mapping ordinary assignments and dependent tasks to a specific milestone remains open under Decision 41.

## Applied gateway scenarios

Execution `5782c782-5d8b-41c6-ac30-b0e9df4f786b` on terminal `term-01a2c53b-25cb-7295-acd9-2fa9cda3a695` ran 28 Rust gateway cases with the reviewed inputs unchanged. It supersedes the earlier selection that used the wrong team module name.

- Current work retained its recorded consent, selected provider and intersected tool scope. The room did not enqueue a second follow-up for the same goal progress.
- Changing the active goal, satisfying a milestone at the same revision, reassigning it, pausing its worker or removing the worker from the roster prevented claim. A pause after claim also prevented preparation. Inspection found the same check in the final admission path.
- A rejected follow-up did not consume an unrelated assignment. Stop and cancellation still prevented delivery. The test for a late owner-scope change also passed.

The [team response matrix entry](../../../packages/gateway-rust/docs/matrix-reviews.json) records the authenticated gateway case under execution `ef7a0639-4133-4e19-9368-05ec6208f9b3`, with both the delivery and coordination inputs fingerprinted. Execution `9d4c5005-f594-41bc-922e-e765fb0a271c` on terminal `term-01a2c55f-558c-74fb-bd35-032348b343ba` passed the matrix, matrix review and API inventory checks. This entry verifies the projectless reply and persona-change behavior. The focused run above exercises the coordinator cases.
