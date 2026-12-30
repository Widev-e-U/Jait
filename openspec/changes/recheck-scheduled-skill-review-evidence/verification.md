# Scheduled skill evidence verification

Execution `0c20c456-ecad-4933-995b-ec68f6c3b0b3` on terminal `term-01a2c55f-558c-74fb-bd35-032348b343ba` passed strict validation before implementation.

The [scheduled mount](../../../packages/gateway-rust/src/runtime/tools_mount.rs) admits the reviewer only with the scheduler's owner-approved job context. The [reviewer](../../../packages/gateway-rust/src/runtime/skill_review.rs) resolves the current owned local project and bounded excerpt before model submission. Before saving a result, it reloads the same Thread, source chat, completion and ordered excerpt in an immediate transaction. The current owner, active project and enabled tools are checked in that transaction. The [proposal service](../../../packages/gateway-rust/src/services/project_skill_proposals.rs) receives the same transaction, checks the base and candidate contents and stores a pending owner decision using the existing format.

The first focused batch `9886cea8-429f-4486-b652-bd5907b70e25` stopped at a fixture compile error reading an unsigned count from SQLite. The seven input files matched. The count fixture now uses SQLite's signed integer type. The reviewer produces no proof that tests ran on a candidate revision before activation. That independent requirement remains open under Decision 36.

## Mounted gateway results

Execution `ca060c92-26d0-4160-869c-a9c7357a4fbd` on terminal `term-01a2c53b-25cb-7295-acd9-2fa9cda3a695` passed all four [skill cases](../../../.jait/artifacts/bible-acp-edit-01a2bd25/skill-and-coordinator-current.log). The mounted reviewer called a local model fixture and refused a revised candidate after the excerpt changed. It also refused a no-change result after the source became ineligible. A current no-change reply recorded the source with no proposal. Completing another Thread during review still allowed one pending proposal for the original eligible source and left the skill file unchanged. The owner route, reversal and bounded tool tests passed. All eleven selected inputs matched.

The combined wrapper reported an unmatched coordinator filter after the skill cases. The separate coordinator result is tracked in its own verification record.
