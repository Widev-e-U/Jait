# Team Chat goal update verification

## Before the mounted regression

Execution `ab89a793-245f-4da9-8074-fe210f3b3b3b` on terminal `term-01a2c55f-558c-74fb-bd35-032348b343ba` ran the current room update statement in an isolated SQLite fixture. The store counted one changed row and the saved room retained the active goal.

Source inspection in execution `14052d1e-e4a6-405a-82b8-d41e75a7e7ef` on that terminal found the existing room readback in the [mounted tool](../../../packages/gateway-rust/src/runtime/team_chat_tool.rs). It compares the stored room after the service updates it. The verification cases will exercise this guard and the transaction's rollback through the tool.

## Mounted room and handoff cases

Execution `8ea374c9-ca78-40f3-b624-311c8099df46` on terminal `term-01a2c577-617d-70dd-8d7e-5a15ed32e4df` ran the saved-goal regression. It passed for foreign room denial, a stale milestone revision, missing independent verification, a retained goal that rolled back the review change, and an authorized retry. Two private relay cases still expected a narrower grant from the recipient's old profile selections. Opening the saved agent's direct Chat normalizes those selections to an empty list under [decision 6](../define-rust-gateway-product/decisions.md#6-give-agents-broad-capabilities-by-default). The assertions now check the source grant and its original consent session, and the fixture checks the profile normalization.

Execution `88b31fbe-c83c-4b1b-9538-c6e568fbcc3d` on the same terminal passed five project review cases, including rollback-sensitive reassignment and coalescing after runner recreation. Its earlier Team Chat filter selected no cases.

Execution `16764cb4-127e-4cf3-99f5-38b5a9982d28` on terminal `term-01a2c577-617d-70dd-8d7e-5a15ed32e4df` passed all 14 mounted [Team Chat cases](../../../.jait/artifacts/bible-acp-edit-01a2bd25/fresh-team-runtime-team_chat_mount-tool-tests-lib.log) and five [project review cases](../../../.jait/artifacts/bible-acp-edit-01a2bd25/fresh-team-services-persona_self_check-reviews-tests-lib.log). The fixture verified both private handoffs with their original consent session and source allowlist. Inspecting the [mounted action](../../../packages/gateway-rust/src/runtime/team_chat_tool.rs) confirmed that the room readback precedes the transaction commit. The rejected result rolls back both the room update and pending review.
