# Shared agent settings in the Rust gateway

The product owner confirmed that saved agents use the same enabled Jait tools and skills. [Decision 6](../define-rust-gateway-product/decisions.md#6-give-agents-broad-capabilities-by-default) now records this choice. [Profile normalization](../../../packages/gateway-rust/src/tools/persona_agents.rs) and [migration 104](../../../packages/gateway-rust/crates/db/src/db/migrations.json) discard legacy selections. The [Plan Run dispatcher](../../../packages/gateway-rust/src/services/plan_runs/workers.rs) rechecks owner, identity, provider and pause state. Its [execution port](../../../packages/gateway-rust/src/services/plan_worker/agent.rs) still applies account-disabled tools and the admitted task tool and path claims. A legacy snapshot's effective task scope remains in its run definition.

Execution `111b7f4f-9a87-49a9-b7c7-fb4e5954c317` passed [strict OpenSpec validation](../../../.jait/artifacts/bible-acp-edit-01a2bd25/inherited-settings-attention-strict.log) before the Plan Run change. Execution `c0d31152-25f1-4858-ae9e-d1cbc96cfc63` passed [strict verification of the skill changes](../../../.jait/artifacts/bible-acp-edit-01a2bd25/shared-skill-runtime-strict.log) before altering the skill loader or Thread creation.

## Authenticated migration and tool controls

Execution `31067fc2-8034-4179-a06a-6b08d4d4409c` on terminal `term-01a2c51a-2fdf-74b1-9325-476779d9ee30` passed the [migration, Plan Run review, supervised ACP dispatch and disabled and reenabled tool cases](../../../.jait/artifacts/bible-acp-edit-01a2bd25/inherited-settings-attention-matrix.log). The migration preserved each owner's tasks. The saved agent received the task's three approved read tools and the model review could read only its selected file. The supervised ACP case also verified that a changed profile revokes work. The initial skill fixture omitted required fields and received a profile validation error. Matrix review files changed concurrently. Only the named passing cases are counted.

## Shared skill scope

The [skill loader](../../../packages/gateway-rust/src/runtime/skills_mount.rs) validates the owned active profile and reads the enabled registry. Existing Thread pins bound the selection, with a second ownership and registry check after Chat ranking. [New team deliveries](../../../packages/gateway-rust/src/services/team_chat.rs) and [scheduled checks](../../../packages/gateway-rust/src/services/persona_self_check.rs) no longer derive Thread pins from the old selections. Explicit pins on existing Threads retain their meaning. The mounted admission and Thread creation checks are tracked separately.

## Authenticated skill settings

Execution `ba89cdd6-595e-4471-863a-3676161e6050` on terminal `term-01a2c527-1a94-758b-9929-0ae8f6655916` passed the [legacy profile Chat and Thread and live skill settings checks](../../../.jait/artifacts/bible-acp-edit-01a2bd25/shared-skill-runtime-matrix.log). The signed-in worker received enabled skills regardless of the old profile selections. Disabling email in Settings removed it from the prompt even when the Thread pinned it. An explicit calendar pin also kept the enabled email skill out of the prompt. The Plan Run, profile migration, team handoff and Chat attention cases passed again.

The scheduled-project case stopped while initializing its fixture repository because the offline runner omitted Git. Execution `0e45b9e9-306e-49a9-a9a1-495dc24a5eb9` validated the updated design. Execution `8e58723f-69a5-4eb6-99e1-481c4a66717a` verified the exact-case Git mount, read-only filesystem and network isolation. The corrected [scheduled-project fixture](../../../packages/gateway-rust/tests/profiles/project_check.rs) includes a legacy selection and checks the stored Thread pins after completion.

## Offline team and scheduled work

Execution `f9fc3548-92a0-475f-bfd2-5e136a275282` on terminal `term-01a2c52c-7068-7873-8ae0-a6c6e5f1502b` passed [all three isolated gateway scenarios](../../../.jait/artifacts/bible-acp-edit-01a2bd25/offline-work-thread-matrix.log). The scheduled check recovered from a historical block, ran the assigned project once, and stored SQL NULL for the new Thread's skill pins despite a legacy calendar selection on the agent. The team assignment stayed queued through a halt and ran once in its own worktree after resume. The creator-bound Thread allowed a title edit and denied changes to the saved agent and workspace, including a workspace redirected through a symlink.

Inspection `7593ca5b-e9a5-406f-a9e7-1e758fdfeb8f` matched all 11 selected application, fixture, and runner files against the frozen manifest. The [team delivery constructor](../../../packages/gateway-rust/src/services/team_chat.rs) supplies an absent pin list when creating a Thread. The authenticated team delivery case establishes the creation and resume path. The legacy profile and pin assertions for skill selection ran in the scheduled and saved-agent fixtures.

## Native coverage check

The [native preflight](../../../.jait/artifacts/bible-acp-edit-01a2bd25/current-native-preflight.stderr) flags three changed reference files. The Rust skill loader and profile tool metadata now match the shared settings changes. The team handoff reference also adds creator binding, which needs its own focused verification. The earlier [matrix review check](../../../.jait/artifacts/bible-acp-edit-01a2bd25/current-matrix-reviews.json) recorded seven stale reviews from the application source. Execution `1929d54d-7752-421d-8e38-bb52dc972d96` verified that the current [matrix review check](../../../.jait/artifacts/bible-acp-edit-01a2bd25/next-matrix-reviews.log) passes. The [worker skill fingerprint review](../../../.jait/artifacts/bible-acp-edit-01a2bd25/native-preflight-worker-skills.log) resolved that reference. Execution `a4f0b97a-f018-46fa-81f1-1dd6fd648f4c` regenerated the matrix and checked it. Native preflight still requests the creator authority and profile tool reviews.

## Mounted Plan Run compatibility

The [serial gateway library run](../../../.jait/artifacts/bible-acp-edit-01a2bd25/mounted-regressions-serial.log) passed all 51 selected tests. Execution `f85204c7-5eb4-494b-bae4-79c72b87269a` confirmed Cargo exit zero and matched all 15 selected inputs before, after, and against the working tree.

The migrated profile dispatched a previously admitted Plan Run with its recorded task tools and claims. Worker eligibility checks covered ownership, provider, instructions and pause state. Pending dependents and interrupted attempts retained their saved state when the worker lost authority. The skill loader passed its owned Thread, enabled-registry and explicit-pin cases.

## Team delivery with a legacy profile

The [authenticated team and scheduled cases](../../../.jait/artifacts/gateway-rust/matrix-batch-x5ph3240/report.json) passed on the updated fixtures. The team fixture seeded a legacy calendar selection and checked that a new delivery stored SQL NULL for skill pins. It also checked rollback, halt, idempotent retry, resume and an isolated worktree. The scheduled fixture verified the same pin outcome. The authenticated team and creator cases rejected changed authority and redirected workspaces. Execution `cb6eb3e9-972a-4fac-b345-c5e0b72502f8` matched all ten selected inputs. The matrix wrapper reported an agent-list review that was stale at snapshot time. Inspection `f8cdafd5-375c-45cf-af07-9f50076a8e8c` subsequently matched every input of the live agent-list review.

## Profile tool contract

The initial profile tool comparison loaded an outdated built copy of the shared schema. Execution `e7f635d7-f0c3-47a8-8df7-78338128000e` rebuilt the shared workspace and verified that omitted and legacy selections normalize to the same fields. Execution `77dbfec8-bb88-4f61-b986-d44cd01793ab` passed all 12 [profile tool contracts](../../../.jait/artifacts/bible-acp-edit-01a2bd25/owner-profile-corrected-contracts.log), including create and update defaults, pause and provider validation, owner scoping and error handling.

## Native reference closeout

Execution `713303f2-b41c-4680-8272-0d06b45ad712` recorded the passing profile tool contract in the native ledger. The creator authority row retains partial coverage and its historical fingerprint because the native and archived gateway differ on moves within the authorized project. The [native coverage preflight](../../../.jait/artifacts/bible-acp-edit-01a2bd25/native-reference-closeout-preflight.log) passed with 540 matching reference and live source paths. Execution `52278ff7-f032-4a46-a2bb-f3905d7bfbd2` passed the [matrix review audit](../../../.jait/artifacts/bible-acp-edit-01a2bd25/reviews-at-native-reference-closeout.log).
