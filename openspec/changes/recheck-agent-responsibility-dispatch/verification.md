# Saved-agent responsibility dispatch

Inspections `7707be73-ff98-4efd-932e-7cb747f1e39e`, `34e4e67b-7888-4cd6-8ace-d51949e5238c`, `877caa3e-fe7a-413d-9164-91fde406d015` and `fcf34c0b-1c70-4ff4-b326-83a66ab3bba0` traced the [runner](../../../packages/gateway-rust/src/services/agent_work/runner.rs) and [completion helper](../../../packages/gateway-rust/src/services/agent_work.rs). A settings lookup is queued after authorization. The private request can be polled before the next 500 ms check, even when a pause committed before the settings read. The separate result transaction guards publication. Team execution and persona self-checks also use the helper. [Input hashes](../../../.jait/artifacts/bible-agent-01a2bd25/before.sha256) identify the inspected paths.

## Specification

Execution `b06ddc11-44b9-4ce4-b7f7-e066518aa78d` on `term-01a2c1c2-fbad-77a2-9dee-83d1b2a9e987` passed [strict validation](../../../.jait/artifacts/bible-agent-01a2bd25/strict.log) before implementation. Inspection `e86dee08-1d6d-4683-965f-3128e9741e92` confirmed the eight inputs were unchanged. The [authorization view](../../../packages/gateway/src/db/migrations.ts) and embedded load query enforce the active claim and tool access. A first settings read can insert the defaults, providing a deterministic point for a fixture to change access before returning settings.

## Submission comparison

The first compilation `c1ea9d09-3011-4b33-9df4-761c1d6e6aae` used a compiler incompatible with the cached dependencies. Using their matching stable compiler, `dc2eacaf-ca5d-4014-9efa-b809e108e797` completed the [original case](../../../.jait/artifacts/bible-agent-01a2bd25/old.log) on `term-01a2c1c6-072b-7dc8-9580-753a0b31b06d`. The unmodified runner submitted the reminder once even after a pause or edit. It suppressed the stale checkpoint in both cases. The proposed comparison then stopped when its path check treated the shared SQL file as Rust source. The [comparison harness](../../../.jait/artifacts/bible-agent-01a2bd25/probe.py) now checks shared files in place. Execution `47adc315-353f-41f2-9131-b185404d5470` on the same terminal passed [all three proposed tests](../../../.jait/artifacts/bible-agent-01a2bd25/new.log).

Execution `0b401493-80ae-4231-8a1a-fce057c1ce3b` stopped before application on a changed queue fixture. Inspection `776ddb48-34d9-4b46-b136-8381f5d47fcd` found a separate change to how the queue compares stored persona IDs. The next batch includes that version and its tests. Execution `59981138-7b9d-4bb4-9f20-972fa4daefc4` on the same terminal checked and applied the [two-file patch](../../../.jait/artifacts/bible-agent-01a2bd25/agent.patch), verified reverse applicability, formatting, whitespace and 118 inputs, and passed the [three applied checks](../../../.jait/artifacts/bible-agent-01a2bd25/live.log).

The probe compiles the selected runner and completion code against cached dependencies, uses default model configuration and replaces connector reads and provider transport. No prompt left the fixture. The unchanged case submitted once, completed and wrote one activity with its checkpoint. The pause and edit each caused zero submissions, no checkpoint, activity or child, and returned work to ready. The embedded tests also deny disabled access, expired and superseded claims, changed profile, subscription or notes, failed settings, changed or absent connectors and cancellation. The probe does not replace gateway compilation.

## Dispatch boundary

The shared helper still resolves settings for team execution and persona self-checks. The [responsibility runner](../../../packages/gateway-rust/src/services/agent_work/runner.rs) repeats the claim and evidence check after settings, then checks stop state before preparing the prompt. No database transaction spans provider I/O. It retains the 500 ms monitor, 90 second timeout and cancellation on drop. An immediate transaction rechecks the claim, evidence and cancellation before saving results. The failure path writes a fixed reason. Connector equality uses the evidence available to the runner, including cached projections. A change after submission cannot recall a request.

## First frozen gateway checks

Execution `b2d54e5c-19b1-4600-83c7-d19ea733020e` passed both saved-agent dispatch cases and the mobile time zone unit case in [the frozen library batch](../../../.jait/artifacts/bible-zones-01a2bd25/zones1-library.log), confirmed by inspection `8614de56-a807-4f02-a885-1a88328baa94`. The overall batch failed one [outcome comparison](../align-responsibility-outcome-limits/verification.md), and six live email inputs changed during the run. The later suites did not run in that execution.

## Authenticated private runner

Execution `fa4e7f99-acb3-4c7c-9e98-7528fce5d9d5` on terminal `term-01a2c4fb-691f-72b4-877f-c938a3343cf5` passed the [webhook and private runner case](../../../.jait/artifacts/bible-replay-01a2bd25/resumed-matrix-default.log). Together with the two dispatch timing cases, this covers authorized admission and settlement and denial before private prompt submission when authority or selected evidence changes. The other failures in that batch concern Chat attention and Plan Run profile settings.
