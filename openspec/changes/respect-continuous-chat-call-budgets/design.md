## Evidence

Execution `f104ee14-ef2c-4444-b255-816ca59a3a92` failed in the [turn coordinator](../../../packages/gateway-rust/src/runtime/chat_turn.rs) at the nested allowance subtraction. The failing binary test supplied unending tool requests and expected a four-round stop. [Saved chat settings](../../../packages/gateway-rust/src/runtime/chat_settings.rs) use continuous execution with a checkpoint interval as documented in the [migration guide](../../../docs/gateway-rust-migration.md). Bounded factories still use a fixed turn limit.

## Design

Calculate a checked remainder after reserving every advertised batch step and direct call, including invalid requests charged as one. In bounded mode subtract prior consumption from the total cap. Continuous mode starts each round with the configured per-round allowance. Use that same remainder for Code Mode calls. Preserve the running total for reporting and the existing per-invocation permission checks. Over-budget requests fail before dispatch. Do not mask an overrun by saturating arithmetic.

## Verification

Exercise a second round at the boundary with nested tools, denied requests and cumulative accounting. Use a finite model script across a configured checkpoint in the binary. Exercise the original hard-stop, no-alert, replay and follow-up expectations with a bounded factory in the HTTP route fixture. Retain the same user-facing behavior on both paths.
