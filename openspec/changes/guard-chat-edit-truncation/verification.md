# Chat edit verification

## Admission and mutation

Inspections `a62b13f5-524e-4528-b766-7fa3e70e32dd`, `3c051fea-561f-439d-80f1-32ec9f0d72b8`, `ef6ed606-3069-4f45-8dec-e98732f47dcc` and `575dc394-474c-4cf4-a896-42ad3c20ba5e` traced the current active-owner check, cancellation wait and subsequent message queries. The write closure selects by session alone and deletes individual identifiers without an enclosing transaction. The existing binary case covers an initially foreign user. It does not change the owner during the wait.

Execution `6c473c65-a779-4034-97ea-1b32c46ec264` passed [strict OpenSpec validation](../../../.jait/artifacts/bible-edits-01a2bd25/strict.log) before implementation. Execution `480a96ba-b5f0-4747-b8d1-656d65e82949` checked [the source inputs](../../../.jait/artifacts/bible-edits-01a2bd25/before.sha256). The ignored accepted-edit case in [the conversation tests](../../../packages/gateway-rust/tests/chat/conversation.rs) identifies a separate risk that journal replay can reintroduce a superseded instruction. Verify that through a subsequent provider request before claiming corrected history across turns.

## Transaction comparison

Execution `68338709-0b0d-46a2-9f0e-599046ba0d21` on `term-01a2c1df-ae1a-7cd9-af2f-dba99e669c43` passed [four comparison checks](../../../.jait/artifacts/bible-edits-01a2bd25/compare.log). In a migrated memory database, the original closure deleted three rows after owner transfer and reported success with a hidden tool row still present. The proposed handler denied changed authority. It rolled back omitted, failed and excess deletions, preserved unrelated rows and the search index and allowed retry.

Inspection `aab1b279-8b29-4f3e-8c1b-ac56d38da455` checked [cancellation and responses](../../../packages/gateway-rust/src/routes/chat.rs). The handler still waits at most five seconds before acquiring write access. The [transaction](../../../packages/gateway-rust/src/routes/chat_edit.rs) verifies current ownership and project before reading contents. It checks row counts and the ordered retained prefix before commit. Failures return a generic error. The subsequent response projection is separate.

Execution `5099130b-7317-4f8a-99d9-6256ab510d64` checked [the patch](../../../.jait/artifacts/bible-edits-01a2bd25/edit.patch), applied it and checked reverse applicability, whitespace, formatting and [the resulting inputs](../../../.jait/artifacts/bible-edits-01a2bd25/after.sha256). The first standalone build resolved its module relative to the temporary crate. After correcting that harness path, `408c1f0d-33b7-4f06-8643-781ae65161d6` passed [all three applied tests](../../../.jait/artifacts/bible-edits-01a2bd25/live2.log). These checks exercise storage with cached dependencies. The authenticated HTTP and model-request cases are recorded below.

## Mounted and authenticated edits

The [serial gateway library run](../../../.jait/artifacts/bible-acp-edit-01a2bd25/mounted-regressions-serial.log) passed all 51 selected tests. Execution `f85204c7-5eb4-494b-bae4-79c72b87269a` confirmed Cargo exit zero and matched all 15 selected inputs before, after, and against the working tree.

The native edit tests passed current-owner and project denials, partial deletion rollback, retry and retained-prefix checks. The [authenticated replay cases](../exclude-superseded-native-turns/verification.md#authenticated-replay-results) passed for the public edit route, foreign owner denial and the next provider request.
