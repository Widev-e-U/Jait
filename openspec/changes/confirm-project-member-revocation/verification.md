# Project member revocation checks

Inspections `1209a31f-19c8-4f9d-8d13-0cff1dee506e`, `732ca9ab-1226-49a5-8fa5-c6573d0eea7a` and `a6272c60-74bf-4178-b2eb-b51dbf2b5d89` traced the active project owner check and self-removal denial in the [route](../../../packages/gateway-rust/src/routes/projects.rs). A successful SQL statement is followed directly by commit and HTTP 204. A skipped delete leaves the same membership, as can an after-delete trigger. The route already maps database errors to a fixed HTTP 500 response. The [existing binary case](../../../packages/gateway-rust/tests/binary_project_membership.rs) covers member denial, owner protection, successful removal and revoked reader access.

Inspections `7209a8d0-80ac-4bea-8af9-b4555f64b4e9` and `1209a31f-19c8-4f9d-8d13-0cff1dee506e` located live membership predicates in [native memory](../../../packages/gateway-rust/src/runtime/chat_memory.rs) and [shared session detail](../../../packages/gateway-rust/src/routes/sessions.rs). They depend on the membership actually being absent. The [baseline](../../../.jait/artifacts/bible-member-01a2bd25/before.sha256) records the route, project service and binary test.

## Revocation comparison

Execution `642b7532-e838-49bc-bd12-e8ac43e5bdb2` on `term-01a2c19c-f56b-760e-84ea-1b56409806ca` passed [strict OpenSpec validation](../../../.jait/artifacts/bible-member-01a2bd25/strict.log) before implementation. Inspection `80f99a3b-51e6-4a08-8298-d7446bfac594` checked the surrounding owner and member requests. The [proposed changes](../../../.jait/artifacts/bible-member-01a2bd25/revocation.patch) keep the same exact project and user key in both database statements.

Execution `15495db1-1065-469c-b9da-3703cfc0b0e0` on `term-01a2c19e-b022-77e6-9396-1f26159df15b` ran the [comparison](../../../.jait/artifacts/bible-member-01a2bd25/probe.py) on fresh migrated SQLite fixtures with the actual route transaction bodies, cached project service and [read-only observer](../../../.jait/artifacts/bible-member-01a2bd25/probe.rs). [Both checks passed](../../../.jait/artifacts/bible-member-01a2bd25/probe.log). The original returned 204 on a skipped delete and a restored membership. The corrected transaction returned 500 on both and on a late statement failure, without exposing the cause. The original timestamp survived each rollback. The observer checked another user in the same project and the same user in another project after failures, successful removal and retry. The non-owner, missing project and self-removal cases remained denied.

Inspections `b9d2941b-57ae-45d6-a1b2-0d519f9c482c` and `9895d7af-90b0-4386-9088-99dc7fbf5ad9` checked the final query and the fixed error and response constructors. The query requires absence and returns no row if a grant survives. The resulting error exits before commit and the route uses its existing generic database failure. The comparison exercises the database closure and response conversion. HTTP authentication and dispatch still need the binary case.

## Applied membership guard

Execution `2af857d8-f4ea-4c9b-a09b-67efda7c87ea` checked the patch and reconciled the pending source changes. Execution `805aed00-d3e8-4f9b-b071-e7d77ee062a5` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` applied the exact reviewed patch after formatting and applicability checks. The [post-application digests](../../../.jait/artifacts/bible-member-01a2bd25/after.sha256) and 34 focused and 80 broader inputs matched. The test uses the same isolated database as the binary and a separate connection for the trigger and committed-state checks. Authenticated execution is pending.

## Commit failure and shared access

Inspections `128947c5-c4ee-4bff-9bc2-6b7de890de67` and `e2fc35fe-bef2-4836-a86a-8ddf0fe0643b` confirmed that the shared session detail query checks active membership in the same statement that reads sharing state. The [observer](../../../.jait/artifacts/bible-member-01a2bd25/observer.py) extracts that query and the applied removal transaction directly from the live routes. It links the locally cached project service. The first compilation used an incompatible toolchain and the next rejected the fixture's unsigned count type. Using the matching stable compiler and an SQLite integer corrected both issues.

Execution `09a10b24-3d9c-4181-a76c-44014dffec59` on `term-01a2c1ab-c9a0-7abc-92a0-baba76dff760` passed [both checks](../../../.jait/artifacts/bible-member-01a2bd25/observer-final.log). The [commit fault](../../../.jait/artifacts/bible-member-01a2bd25/observer.rs) used a deferred constraint so deletion could succeed and the absence check pass before commit failed. The response was the generic 500, the connection returned to autocommit and the independent reader saw the original timestamp, membership, list entry and sharing grant. Removal and retry then returned 204. The removed member lost the project and shared session grant while the owner, another member and a second project retained their access. Authentication and the HTTP router are outside this comparison.

## Authenticated verification blocked at admission

Execution `443b1d64-3a2c-4543-956c-e0bec9e4150f` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` matched all 80 selected live and frozen hashes before and after the [29-case attempt](../../../.jait/artifacts/bible-member-01a2bd25/member1.log). The [matrix runner](../../../.jait/artifacts/bible-member-01a2bd25/member1-matrix.log) recorded 23 stale reviews and reached its 900-second command admission limit with exit 75. Only [the input inventory](../../../.jait/artifacts/gateway-rust/matrix-batch-sv9934_9/inputs.sha256) was produced. None of the 29 cases ran. Inspections `fbde827d-2fc1-4e92-a7ce-3513e37af177` and `85f7b43c-4271-415f-a59a-43a2c1801a76` found process 2736857 holding the command lock for Cargo tests and four other waiters. No competing command or lock was changed.

Inspections `6d13d0f5-db44-4e17-a4e8-17814f19aba6`, `57e5696f-ef78-4d05-bd7f-5d6fe64d8c15`, `f649cd39-7275-4715-a5c4-0908d901786c` and `3d4f2a5e-7995-4775-8b63-370ef787f10a` compared the selected cases with the remaining checklists. The [Thread fixtures](../../../packages/gateway-rust/tests/binary_thread_turns.rs) check private failure details, fresh verification pauses, owner and foreign receipt state, six continuous rounds, team and goal suppression and duplicate queue admission. The [Plan Run fixture](../../../packages/gateway-rust/tests/plans/worker_review.rs) checks no provider traffic under exhaustion, independent local work, reset, read scope and redaction. These inspections identify the expected assertions only.

## Isolated gateway results

The authenticated owner route rejected foreign removal and reported failure when triggers ignored, reversed or failed a deletion. Independent reads preserved the grant on failure. Removal and retry then succeeded. Project activity followed current membership.

- [project_membership_is_owner_managed_and_revocable](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/028-binary_project_membership.log)
- [project_activity_reaches_only_current_members_through_the_binary](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/016-binary_ws_messages.log)

See the [shared run and its limits](../use-scheduler-zones-for-mobile-routines/verification.md#initial-gateway-run). Only the listed cases are counted here.
