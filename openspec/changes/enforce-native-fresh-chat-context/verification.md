# Fresh Chat context verification

## Before Rust changes

The authenticated [session creation path](../../../packages/gateway-rust/src/routes/sessions.rs) saves execution posture for a new Chat. The [native memory binding](../../../packages/gateway-rust/src/runtime/chat_memory.rs) and [conversation tools](../../../packages/gateway-rust/src/tools/conversation.rs) check existing ownership and project scope. Source inspections `39ab8752-1e19-450b-bdba-9be2947af365`, `33c4d0c9-d43a-4a8b-ba37-2d61e7ffb516` and `3fd2da6f-e123-4f3d-8b64-4a2ff359cd71` found no fresh-start distinction in session creation or these reads.

Execution `4ea1f755-8400-4de4-9e4b-4977356e0d18` passed strict OpenSpec validation before the Rust changes. Execution `e261e92b-7530-4f7a-8163-8d3f7dacd042` checked the staged migration and durable turn predicate in an isolated SQLite fixture. Missing, invalid, failed and cancelled terminal events kept the fresh boundary. A completed answer lifted it for the matching owner. Removing the session removed its marker.

The staged Rust regression covers first-turn memory and history reads, retry, ordinary access and saved history. The staged authenticated case covers session creation, an unauthenticated caller, unsupported and repeated choices, and the mounted history lookup.

## Applied gateway change

Executions `7cd0f8af-8967-489f-83b0-f53dc5fbc2b0` and `7fb83cba-0eae-43a7-b89a-5895792fd556` on terminal `term-01a2c55f-558c-74fb-bd35-032348b343ba` applied the implementation and mounted and authenticated tests. Session creation writes the marker in the same transaction. The mounted context readers consult the durable turn result under their owner checks. The binary fixture captures the first model request and checks that an ordinary Chat can retrieve the new answer after it is saved.

## Mounted context tools and cross-chat review

Execution `16764cb4-127e-4cf3-99f5-38b5a9982d28` on terminal `term-01a2c577-617d-70dd-8d7e-5a15ed32e4df` passed all 18 [mounted memory and history tests](../../../.jait/artifacts/bible-acp-edit-01a2bd25/fresh-team-runtime-chat_memory-tests-lib.log) on matching inputs. The fresh caller had no prior memory or history access before the first answer or after error and cancellation. An explicit other-chat target and an unrelated Thread yielded no data. A foreign owner could not read memory, and the fresh caller could not forget an earlier Chat's memory. A durable completed answer restored authorized retrieval, and an ordinary Chat could search the saved fresh answer.

Inspection `9d6c240c-d632-4d03-b333-5e1aa844a997` found that cross-chat status can read queued message excerpts. Execution `f3179d27-824c-4410-a7c7-cd371671ea37` passed strict validation of the status scenario before the [review guard](../../../packages/gateway-rust/src/routes/chat_destinations.rs) changed. The first binary run was cancelled after inspection found that the fixture had omitted the second account's invitation. The binary fixture uses an owner-issued invitation and checks reviewed status before and after the first completed answer.

Execution `d9dbdd2e-a618-4d64-92a6-e64e10e93d3d` passed the API inventory and native coverage preflight after the revised fresh-chat change. At that checkpoint four session review fingerprints needed frozen authenticated route evidence. [API inventory](../../../.jait/artifacts/bible-acp-edit-01a2bd25/fresh-chat-api-inventory-check.log) · [Native preflight](../../../.jait/artifacts/bible-acp-edit-01a2bd25/fresh-chat-native-coverage-preflight.log)

## Authenticated provider, status and ownership checks

The first completed binary run passed both cases, and its final review check detected a concurrent change to the review ledger. The [certified repeat](../../../.jait/artifacts/bible-acp-edit-01a2bd25/fresh-chat-authenticated-certified.log) passed both cases and checked all source and review fingerprints. Execution `fea1243d-ab82-4730-a158-e380f6131190` on terminal `term-01a2c53b-25cb-7295-acd9-2fa9cda3a695` records the certified result.

The first model request contained the new message and omitted the earlier message and saved memory. A fresh caller received no earlier Chat status before a durable answer. Afterward the normal status path required individual approval and returned the queued excerpt. An ordinary Chat found the saved answer. The route rejected an unauthenticated create, unsupported and duplicate mode selections, an uninvited second registration, and the invited second account's access to the owner's Chat. [Authenticated regression](../../../packages/gateway-rust/tests/binary_session_routes.rs)

The first-turn marker and terminal predicate use the session, owner and persisted turn result. Provider selection does not participate in that check. The native turn reader assembles history from the same authorized session, and native memory and history reads independently consult the marker. [Turn store](../../../packages/gateway-rust/src/runtime/chat_store.rs) · [Conversation tool boundary](../../../packages/gateway-rust/src/tools/conversation.rs)
