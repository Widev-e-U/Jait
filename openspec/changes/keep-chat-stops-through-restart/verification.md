# Chat stop recovery verification

OpenSpec strict validation passed before the Rust implementation in terminal execution `c49905a5-5392-438b-bf24-c9d61254e9a7`. The focused Rust run passed all six checks in execution `28d30d0d-c2e6-43c8-b6f1-7e56a441b653`.

| Scenario | Evidence |
| --- | --- |
| The owner stops queued recovery | The gateway route test acknowledges with `cancelled: false`, then fails to claim the old candidate and dispatches no provider call. The original user message remains in history. |
| A stop races an in-flight start | The same test admits and claims recovery before stopping. The route acknowledges with `cancelled: true`, the lease is cancelled, and the attempted restarted write fails without recreating eligibility. |
| A different user tries to stop recovery | The route returns HTTP 404. The original owner's candidate remains claimable. |
| A promoted successor has replaced the selected turn | The queue regression runs the explicitly selected entry next and keeps the remaining order. Source inspection confirms both checks on the active control skip retry removal if the selection is stale. |
| A normal interruption remains eligible | The lifecycle tests cover atomic, idempotent reconciliation and the conditions for renewing the retry budget. The isolated binary tests recovered active chats after graceful shutdown and an abrupt crash, and verified that reconnect replay preserved the transcript across restart. |

The stop route checks the active session owner before acting. Retry removal, claim and the first recoverable write go through the database writer. The first write checks the same cancellation token used by the stop. Retry removal addresses only the matching recovery row and leaves the turn and journal in place. The response still indicates whether a live turn was signalled.

The direct binary run `d2a265da-85b7-4b51-b798-708462c65687` stopped at startup because the managed gateway held the Linux server slot. The contract test target uses the existing compile-time isolation of `gateway-native` and leaves the managed process in place. The fixture and harness design passed strict OpenSpec validation in `b62bd506-ae68-4156-8501-252148a050c5`. All three recovery scenarios passed in isolated binary execution `8799da95-c51d-4ecf-9eef-1f5204c6ae78` on terminal `term-01a2bd45-d916-7ce9-b37e-9f91d0ee9e43`. Both restart tests check that a denied stop leaves the retry in place, an acknowledged owner stop removes it, and the stopped chat has no successor turn. The abrupt fixture kills the child immediately after the stop acknowledgment.

Targeted Rust formatting and whitespace checks passed in `b6cb341d-1243-4d72-8c4a-5833e5160e52`. The isolated contract target is `node tests/contract/run.mjs test --test gateway_rust_chat_sessions recovery::`.
