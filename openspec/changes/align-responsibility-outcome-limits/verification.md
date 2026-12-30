# Responsibility text verification

Execution `b2d54e5c-19b1-4600-83c7-d19ea733020e` passed 135 cases and failed the agent outcome comparison at sample 6 in the [frozen batch](../../../.jait/artifacts/bible-zones-01a2bd25/zones1-library.log). The post-run source check also detected concurrent changes to six email inputs. Contracts and registry checks did not run. Inspections `0997f134-20d2-4138-880b-1aead057b7a8`, `8bfb9e28-c605-4931-b5f1-5c4ecc23cd20` and `b1bbc9ec-f4b0-4f5a-b707-96ac2fe75f49` identified a supplementary-character boundary at the result check. Execution `216f7ce7-2c7d-4c2c-8438-af53078b2417` reproduced acceptance of samples 6 and 7 with both reference copies. The installed Zod 4.6.7 code and schema probe in `1f4a8009-dc2d-48b0-b870-44e53b8fb7f4` showed that a limit of two accepts two emoji and rejects a three-code-point sequence.

Execution `3ab83f64-3fd8-40ad-9b6f-e3625005d66b` checked [the inputs](../../../.jait/artifacts/bible-outcomes-01a2bd25/before.sha256) and passed [strict OpenSpec validation](../../../.jait/artifacts/bible-outcomes-01a2bd25/strict.log) before implementation.

## Applied outcome checks

Execution `c1756d3e-f904-4437-983d-409395631662` on `term-01a2c1c6-072b-7dc8-9580-753a0b31b06d` changed [the validator](../../../packages/gateway-rust/src/services/agent_work.rs) and [the boundary tests](../../../packages/gateway-rust/src/services/agent_work/contract_tests.rs). All [three isolated tests](../../../.jait/artifacts/bible-outcomes-01a2bd25/live.log) passed, including all 27 comparisons with the TypeScript service. The [probe](../../../.jait/artifacts/bible-outcomes-01a2bd25/probe.py) compiles the outcome and transaction code against cached dependencies, with an in-memory database and no live model. Execution `883187bf-960a-425d-941d-0d8a494a0c4b` checked formatting, whitespace and [the new source hashes](../../../.jait/artifacts/bible-outcomes-01a2bd25/after.sha256) across 87 focused and 127 broader inputs.

Inspection `d5b38cbf-0d4f-42c7-9d72-c1eb01d23bd9` checked the shared SQL and transaction. Only the three schema length comparisons changed in production. Results and requests retain trimming, notes keep significant whitespace and previews remain bounded to 500 UTF-16 units. The current-claim check, peer list, immediate transaction and final authorization check remain in place. The tests verify full stored text and a single activity and child at the limits. They reject oversized fields, an unauthorized peer and an already consumed claim. An overlong second question leaves no first child, checkpoint or activity.

## Mounted responsibility controls

The [serial gateway library run](../../../.jait/artifacts/bible-acp-edit-01a2bd25/mounted-regressions-serial.log) passed all 51 selected tests. Execution `f85204c7-5eb4-494b-bae4-79c72b87269a` confirmed Cargo exit zero and matched all 15 selected inputs before, after, and against the working tree.

The integrated gateway passed dispatch authority and storage-scope checks, including permission withdrawal after settings lookup, changed connector evidence and owner-scoped outcome history. The exact responsibility result and atomic handoff boundary tests have a separate targeted run.

## Gateway outcome limits

Execution `477e53d8-48d1-4e90-b14c-96f852963b4b` confirmed Cargo exit zero for all 12 selected library tests and matched the nine recorded inputs against the checkout. See the [gateway test log](../../../.jait/artifacts/bible-acp-edit-01a2bd25/queue-restart-outcome-regressions.log).

The gateway passed the Unicode boundary and reference outcome comparisons. The atomic handoff case checked oversized fields, an unauthorized peer and a repeated claim, along with successful persistence at the allowed limit.
