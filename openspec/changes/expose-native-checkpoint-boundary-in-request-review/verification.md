# Native checkpoint request review verification

Strict OpenSpec validation passed before the source edit in execution `676fe0e3-f2a4-4df0-92b7-56dc7a2fc0cd`. The updated runtime and scenario fixtures passed formatting and whitespace checks in execution `3673c2ec-2a5d-4bf1-81e8-107c0860cc55`.

Direct inspection found that the native coordinator takes a generated boundary from the durably sourced prompts already used by compaction. Journal replay and imported history take their boundary from the same-session, owner-bound checkpoint query. Replay marks omission notices without a source. The diagnostic tracks a system-message position beside the request, measures the final checkpoint before the provider applies cache annotations and records its estimated contribution without storing the included text in the diagnostic. Both fitters preserve the order of the system messages. The existing review checks current chat ownership, and shared events only include conversational fields.

The focused batch is tracked as execution `d78d9413-b300-43da-84b8-fd86c95002af` on terminal `term-01a2be0f-4319-7a5d-9932-0dbc67e0219d`. The compiler found that the unbatched coordinator path still passed only tool excerpts. Both coordinator paths now pass the same request sources, and the fixture stops its local provider after the assertions. The first run ended before any tests.

The separate Rust matrix review check reported stale Floorplan evidence in execution `3b651e59-2ccd-4cd9-8fbb-11aa54e511ce`. Its listed inputs were the Floorplan binary tests and two Floorplan source files. The focused checkpoint scenarios have their own tracked execution.

The corrected checkpoint and current-project search scenarios run together in execution `7bc6c877-29f0-466c-841d-1c64d35dae80` on terminal `term-01a2be2e-6881-7265-ae1b-cfb7989c62b0`.

The corrected batch exited successfully with 28 passing tests and one unrelated Bun differential ignored. The live model fixture checked the generated, replayed and resized checkpoint boundary, the estimate after projection and the absence of the diagnostic in the provider request. Owner-only diagnostics, shared-event filtering, and omitted or invalid checkpoint boundaries also passed.
