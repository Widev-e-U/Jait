# Local project undo verification

Execution `0d9d18ed-8a7f-483e-8d22-7cc9ae3292f4` on terminal `term-01a2c53b-25cb-7295-acd9-2fa9cda3a695` passed strict OpenSpec validation before the source change. Execution `17ae5a61-67fe-4e6b-b3c4-75aa3c906ed6` on terminal `term-01a2c577-617d-70dd-8d7e-5a15ed32e4df` passed formatting and whitespace checks and captured the [reviewed source hashes](../../../.jait/artifacts/bible-acp-edit-01a2bd25/project-checkpoint-current-inputs.sha256).

## Source and authorization

The [local project routes](../../../packages/gateway-rust/src/routes/project.rs) resolve the authenticated owner's project or local surface, confine the requested path and look up the checkpoint by owner and resolved path. The [mounted file tools](../../../packages/gateway-rust/src/runtime/chat_tools.rs) use the same checkpoint store with their scoped file operations and consent checks. The native patch also compares its prepared input before writing.

The store keeps the original text for review and records the last successful write. It serializes gateway writes, acceptance and undo under the same lock. Later writes and undo verify live contents against the recorded length and digest. A conflicted entry keeps its original and the batch route can still restore other files. The check covers changes observed at the point of comparison. External writers use their own synchronization. The [web review handlers](../../../apps/web/src/hooks/useChat.ts) mark an edit rejected only after successful undo. Conflicted paths remain pending in the review.

## Runtime cases

Execution `57ad114a-4955-4db0-ba20-4674da7ae6cc` on terminal `term-01a2c577-617d-70dd-8d7e-5a15ed32e4df` passed six [authenticated binary cases](../../../.jait/artifacts/bible-acp-edit-01a2bd25/project-checkpoint-binary-tests.log) against matching inputs. They covered owner and project boundaries, repeated writes and undo, accepting a new baseline, and restoring an independent file in a batch containing newer edits, deleted files and changed drafts. The team delivery control also passed. The same execution exited 1 because the isolated library runner stopped at executable selection before any mounted tests ran.

Execution `adb9a2b2-b0af-4d8c-9815-4ad350c153a4` on the same terminal passed all six [mounted cases](../../../.jait/artifacts/bible-acp-edit-01a2bd25/project-checkpoint-tool-tests-locked.log) with matching inputs before and after the run. The ordinary Cargo path retained build queue admission. It verified that mounted edits preserve later changes, path and consent refusals leave protected files alone, and saved-agent and scheduled callers obey current project authority.
