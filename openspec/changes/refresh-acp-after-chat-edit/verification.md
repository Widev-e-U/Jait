# Warm local provider verification

Inspections `0911a99a-9810-4de1-9ee7-b508660fc9ef` and `95d46a2a-2953-481f-9c4d-645fdcf0a6b5` traced the local [ACP pool](../../../packages/gateway-rust/src/runtime/chat_acp.rs). An eligible parked session resumes under the same provider session identifier. The reuse prompt intentionally sends the current request without replaying the durable transcript. The [accepted edit route](../../../packages/gateway-rust/src/routes/chat.rs) truncates saved messages and rebuilds the visible transcript without retiring this pool entry.

Inspections `8d0d387b-7983-4429-8e79-ee6f360766d6` and `b62a9d7a-2d4f-4f5c-b10a-62f4e8c58dd7` confirmed that the gateway already shares the [idle session reservation](../../../packages/gateway-rust/src/routes/chat.rs) between device changes and chat admission. Its release wakes queued work. The settings-backed [factory](../../../packages/gateway-rust/src/runtime/chat_settings.rs) has the application pool, which can close the edited chat's provider session using the existing targeted cleanup. These findings still need an authenticated synthetic-provider comparison.

## Specification and proposed patch

Execution `2764f704-d5fe-4031-a1b3-afcc5e593773` passed [strict OpenSpec validation](../../../.jait/artifacts/bible-acp-edit-01a2bd25/strict.log) before implementation. Execution `2a191378-4d30-494c-876e-37beb89e1ed3` created and checked the [proposed patch](../../../.jait/artifacts/bible-acp-edit-01a2bd25/retire-warm-acp.patch) on a separate copy. It reuses the idle session reservation and carries it through database settlement and targeted provider retirement in an owned task. The proposal adds an authenticated two-chat fixture and a mounted check for a dropped edit request while provider retirement is still in progress.

Execution `00f09265-e93c-45e4-9404-38f0afa70cb0` checked the synthetic agent's recorded initialization, two different prompt responses and close acknowledgement. It also checked the patch against the current source. This fixture check used no gateway and establishes the expected responses for the authenticated comparison.

## Applied reservation and provider retirement

Execution `d6ff9208-7352-4ad6-9b5f-bf274a6e5176` checked the applied digests and whitespace. The interactive edit runs in an owned task with the idle reservation, so a dropped caller cannot let a follow-up begin before the transaction and provider teardown settle. Only a successful edit asks the factory to stop the targeted ACP session. The provider pool removes the entry before closing its transport and releases the existing tool grant. The [authenticated comparison](../../../.jait/artifacts/bible-acp-edit-01a2bd25/warm-matrix.log) is tracked as `829840b7-c51e-4243-8f56-b58463d5a38e`. The mounted disconnect control is recorded below.

## Authenticated provider transcript

Execution `829840b7-c51e-4243-8f56-b58463d5a38e` on terminal `term-01a2c4fb-691f-72b4-877f-c938a3343cf5` passed the [warm chat edit and ACP owner-instruction cases](../../../.jait/artifacts/bible-acp-edit-01a2bd25/warm-matrix.log). The synthetic provider recorded the old and corrected transcripts. A foreign edit, mismatched text and a failed database write left the warm process available. A successful edit closed only the edited chat's process. The replacement prompt included the retained turn and correction, with the superseded turn absent. A follow-up reused the new process and the unrelated chat kept its original process.

The same batch passed all four authenticated native replay controls. The attention and Plan Run fixtures failed and are recorded separately. The gateway library result for a dropped edit request is recorded below.

## Mounted disconnect control

The [serial gateway library run](../../../.jait/artifacts/bible-acp-edit-01a2bd25/mounted-regressions-serial.log) passed all 51 selected tests. Execution `f85204c7-5eb4-494b-bae4-79c72b87269a` confirmed Cargo exit zero and matched all 15 selected inputs before, after, and against the working tree.

The edit kept the idle-session reservation after its HTTP request dropped. The fixture held provider retirement open and verified that a follow-up could acquire the reservation only after retirement settled. The authenticated warm provider comparison above covers the replacement transcript and the independent chat.
