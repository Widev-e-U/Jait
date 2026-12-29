## Context

The [native coordinator](../../../packages/gateway-rust/src/runtime/chat_turn.rs) associates a saved user instruction with a message ID and a position in the conversation. The [native provider](../../../packages/gateway-rust/src/runtime/chat_settings.rs) receives the prior instruction position after coordinator projection and retains the instruction through provider sizing. The [saved review](../../../packages/gateway-rust/src/routes/chat_supervision.rs) already checks retained user messages within its owner snapshot.

## Design

1. Carry the prior instruction's durable identity alongside the native request and tie it to the projected prior position. Use the verified message IDs from journal replay and imported history. Omit the diagnostic when there is no verified prior instruction. Synthetic guidance cannot serve as the source.
2. Check the user role at the known prior position. Measure that message and report the estimate only after successful native projection. The provider sizing path retains prior user content verbatim or rejects the request. Keep the identity outside the model payload and avoid matching by prompt text.
3. Add an optional prior instruction diagnostic to owner review. Reuse the retained user message check. Preserve the selection reason and estimate when the original is unavailable, and omit the original reference. Preserve review for saved requests written before the field existed.

## Verification

Compare each request captured by the provider fixture with its review record after normal continuation, saved checkpoint replay and a smaller provider limit. Use repeated prompt wording with different IDs to check identity. Cover missing provenance, a rejected request, removal of the earlier message, foreign review access and provider payload isolation.

Strict OpenSpec validation passed before the runtime edit in execution `9d65e74c-4447-4d2f-b3c1-f2359adc22a7`. The estimate covers the included message after existing source ingestion limits. Provider sizing preserves that included user message, including any excerpt produced during legacy history import.
