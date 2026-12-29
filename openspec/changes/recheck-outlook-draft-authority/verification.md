# Outlook draft dispatch

Inspections `15e982f1-dfae-4d11-b054-53e1102fd77f`, `8a125acd-ae55-4059-a32d-33780b7b2760`, `6e7d8889-4729-4d19-97f5-cbb7514f7510` and `f9e65ce3-55ee-47b8-831a-d7c8be112a1d` traced the [personal tool](../../../packages/gateway-rust/src/runtime/mail_tools/outlook.rs), [owned mailbox](../../../packages/gateway-rust/src/services/email/service/outlook.rs) and [Graph operation](../../../packages/gateway-rust/src/services/email/outlook/operations.rs). After approval the tool checks permission before opening the mailbox. The provider then reads the version and up to 40 pages of attachment metadata. An unchanged draft goes directly to the send request. The tool checks authority again for a UI refresh after the send. The [existing binary fixture](../../../packages/gateway-rust/tests/email/outlook.rs) checks individual approval, changed content and one accepted write. The [inspected inputs](../../../.jait/artifacts/bible-outlook-01a2bd25/before.sha256) include both the fixture and its test gateway.

## Specification

Execution `924481ed-8a0f-4e1b-bab1-7c8ef9a9030b` on `term-01a2c1b7-60e7-75b4-ba53-eda785751b38` passed [strict offline validation](../../../.jait/artifacts/bible-outlook-01a2bd25/strict.log) before implementation.

## Provider comparison

Execution `c92fd5ee-5158-4b1d-a958-3df474744445` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` used the [provider harness](../../../.jait/artifacts/bible-outlook-01a2bd25/probe.py) with production operations and request serialization, plus an in-memory Graph fixture. The [original code](../../../.jait/artifacts/bible-outlook-01a2bd25/old.log) issued a send request even when permission was withdrawn during the last attachment lookup. The [proposed change](../../../.jait/artifacts/bible-outlook-01a2bd25/new.log) passed seven cases. An absent review, changed recipient or attachment, denial after the second attachment page and cancellation while permission was pending all prevented submission. An authorized draft produced one request. A simulated uncertain response did not trigger a retry. The harness contacted no mail provider.

## Applied implementation

Execution `0345ee87-72c6-4a38-9526-8e2f777ce083` on the same terminal applied the [reviewed patch](../../../.jait/artifacts/bible-outlook-01a2bd25/outlook.patch) with digest `ed7976d590fe63f8b479f8c0a92467558be82a0e4288ac64684526325f09560b`. Formatting, whitespace and reverse applicability passed. The input checks covered 55 focused paths and 101 broader paths, including the sources for 32 named binary cases. All [seven provider tests](../../../.jait/artifacts/bible-outlook-01a2bd25/live.log) passed again on the applied code.

Inspections `cdc92dea-7e35-44d7-9d2b-529d123ea46d`, `3ffe07fd-800d-4f37-95bd-f1df22583fd9`, `60e5eb36-963c-4627-8c78-758757c665f2` and `d51bb432-e3a1-4ad8-b066-26d0aa4946b8` traced the single runtime caller. Only email_draft_send constructs a [one-use approval](../../../packages/gateway-rust/src/services/email/outlook.rs). It captures the caller and approved account. The provider compares the reloaded draft and attachments first, then awaits the current account and tool authorization immediately before sending. The existing personal session, owner, project path and enabled-tool checks still apply. The generic denial discloses no changed account data. The existing timeout and cancellation scope covers this wait. Once submission starts, revocation cannot recall the request.

The [authenticated fixture](../../../packages/gateway-rust/tests/email/outlook.rs) changes tool availability, chat project, account details or chat existence during the last attachment lookup. It requires a fresh approval after restoring access. Execution through the mounted gateway remains pending.

## Gateway build

The [initial gateway build](../../../.jait/artifacts/bible-outlook-01a2bd25/outlook1-compile.log) stopped before library tests. The snapshot passed an unsigned revision to four SQLite statements in the Thread responsibilities route. All 55 focused inputs matched manifest `8ee560b21f17fe01470b590ff4368bdef35edc5f71ae02d3a3e0f30316911933` on both sides of that [failed check](../../../.jait/artifacts/bible-outlook-01a2bd25/outlook1.log). Inspection `e9dc3792-f790-4e99-ac10-8f4be0a42ce7` found a concurrent checked conversion to i64 in the working tree. The next snapshot includes that correction and the additional preview test. No Thread source was edited for the Outlook change.

Execution `80ff7b6b-00dc-4138-81a2-09dfe2c7d56a` reused the same terminal for the [refreshed build](../../../.jait/artifacts/bible-outlook-01a2bd25/outlook3.log). Both compilers received SIGTERM after admission. The cause was undetermined. All 55 inputs matched manifest `b4a3a47b7afcafe23711b731a163461dc496d240c009540a638d24f066073033`. No library cases ran. Inspections `b0677e01-4bac-43d8-917b-9fadfbebf178` and `d09b9426-2e60-47c0-b9be-f61f79596f06` found separate build and compiler jobs holding the two shared locks. The latter inspection confirmed all 101 broader inputs and the names of all 32 requested binary cases.

Execution `b2843760-3e67-42c6-a637-9cd44b1206e3` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` stopped with no exit code during [queue admission](../../../.jait/artifacts/bible-outlook-01a2bd25/outlook5-matrix.log). Inspection `419889c7-2aea-4ec9-9505-cde1c2753de9` found only an input manifest, no report and no remaining matrix process or build lock holder. All 101 inputs matched before the attempt. No test result was counted.

## Isolated gateway results

The personal tool denied submission on changes to tool availability, project binding, mailbox or chat during attachment lookup. Fresh authorization and unchanged reviews succeeded. Version and collection checks passed. The provider was a local fixture. No external message was sent.

- [outlook::mail_tools_outlook_review_tracks_draft_versions_and_collection_scope](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/029-binary_email_refresh.log)
- [outlook::mail_tools_outlook_rechecks_authority_before_submitting_a_reviewed_draft](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/030-binary_email_refresh.log)
- [mail_tools_require_exact_account_and_individual_change_approval](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/031-binary_email_refresh.log)

See the [shared run and its limits](../use-scheduler-zones-for-mobile-routines/verification.md#initial-gateway-run). Only the listed cases are counted here.
