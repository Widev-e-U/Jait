# Unified approval design

Give users one decision they can review from chat, the inbox or an Android modal.

## Current behavior and choice

[Android push routing](../../../apps/mobile/android/app/src/main/java/dev/jait/mobile/JaitMessagingService.java) calls the modal path for questions with a questions array. Consent goes to the notification path. [Presentation policy](../../../apps/mobile/android/app/src/main/java/dev/jait/mobile/AgentQuestionPresentation.java) selects notification-only on locked or inactive screens. [The overlay](../../../apps/mobile/android/app/src/main/java/dev/jait/mobile/AgentOverlayWindow.java) checks drawing permission and its default callback submits question answers.

Extending only Android would improve presentation but leave stale decisions on other devices. A separate inbox database would duplicate the pending state and require reconciliation. Prefer a shared view of existing consent and question records using the [attention key](../../../packages/gateway-rust/src/services/attention.rs). Keep each original service responsible for authorization and resolution. A decision waits only on its originating task.

## Android presentation policy

Use one selection policy for questions and consent in `AgentQuestionPresentation.java`. In `JaitMessagingService.java`, apply device and privacy restrictions first, then explicit overrides, then adaptive selection. Pass urgency and blocked-work information from the gateway and evaluate availability and current activity locally from permitted signals. Treat missing context as unknown. Prefer a discreet notification when interruption value is unclear.

Keep the direct activity fallback for an eligible interruption only. A notification-only decision must never launch an activity automatically. Choosing a presentation does not resolve a request or weaken authentication.

## Implementation order

1. Capture both Rust payload types in [push tests](../../../packages/gateway-rust/src/services/mobile_push_tests.rs) and cover receipt, device state, permission, missing detail and failed presentation in [Android tests](../../../apps/mobile/android/app/src/test/java/dev/jait/mobile/AgentQuestionPresentationTest.java). Reproduce on a test device with redacted routing diagnostics before attributing the reported regression.
2. In [session waits](../../../packages/gateway-rust/src/runtime/session_waits_host.rs) and [attention](../../../packages/gateway-rust/src/services/attention.rs), expose an owner-scoped pending snapshot with kind, request ID, revision, origin, expiry, allowed actions and review link. Keep sensitive previews behind authenticated retrieval. Add fields compatibly. Reuse existing records initially. If revisions cannot survive restart, add durable revision storage and test migration before enabling editing.
3. After step 2, validate ownership, expiry and revision atomically in [consent](../../../packages/gateway-rust/src/routes/consent.rs) and [questions](../../../packages/gateway-rust/src/routes/user_questions.rs). Supersede edited requests, reject stale replies and clear resolved items across devices. Older clients without revision support must open current review for edited requests.
4. After the contract in step 2, develop web and Android in parallel. Extend [pending approvals](../../../apps/web/src/lib/pending-approvals.ts) and [notification center](../../../apps/web/src/components/ui/notification-center.tsx) with a shared inbox and inline review. Route eligible Android consent through a dedicated approval view and consent callback. Preserve the existing question callback and fallback behavior.
5. After steps 3 and 4, test concurrent answers, offline edits, revocation, expired requests and blocked overlays against the [acceptance scenarios](specs/action-authorization/spec.md). Verify that a stale notification cannot authorize a different action. Test adaptive selection and both override directions with locked, active and permission-denied devices.

## Review multiple decisions safely

Build groups from pending items the reviewer may see. Keep each originating task and revision. Resolve prerequisites before presenting dependent actions as ready. For a shared question, validate the audience again before returning the answer to each task. Collapse retries of the same action by identity. Similar wording alone cannot establish that two actions are identical.

In [Rust consent routes](../../../packages/gateway-rust/src/routes/consent.rs), add a separate operation accepting explicit request IDs and reviewed revisions. Existing approve-all paths can target the current session queue or enable ongoing approval. Keep those paths out of the selected batch flow. Never request a full-access switch from this operation.

Validate the selection and aggregate risk on the gateway. Recheck eligibility at resolution, return per-item outcomes and synchronize pending views. Test late arrivals, stale revisions, duplicate submissions, revoked access, cancelled prerequisites and mixed-risk groups. Clients without selected-batch support should retain individual review.
