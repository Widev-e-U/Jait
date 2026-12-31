## Why

The gateway’s Rust source tree had 506,440 lines at the first count, including tests. Tool names, request checks, persistence code and test setup appear in multiple places. Small differences in those copies already affect cancellation, recovery and access decisions.

## What Changes

- Define tool names once. Keep the existing export order, registration order, gates, validation messages and input conversions. Honor either cancellation flag. Reject malformed browser policies and enforce denials for aliases.
- Reuse the approved Git request and local plan checkout checks. Keep owner, repository, cancellation and authorization checks at their existing boundaries. Restore commit summaries with an allowed Git operation.
- Share authentication, URL decoding, error responses and plan options across matching handlers. Preserve the order of login, ownership and input checks.
- Share thread access, stop and recovery logic. Ignore obsolete follow-ups and session events. Keep omitted thread fields unchanged and clear old model settings on a provider switch. Respect provider and repository pins, account identity and Windows paths when selecting a device.
- Share chat event preparation, live delivery, statistics and history projection. Preserve file decisions, transaction boundaries, prompt positions and the latest reply on size-limited pages.
- Bind delayed WebSocket checks to the original login and connection. Share paired event delivery while retaining checks on the recipient and chat. Use one decision transition for both batch consent paths.
- Restore local Messenger delivery, standard room-key exchange and older backup imports. Preserve sender, recipient and integrity checks.
- Remove the unmounted architecture router and storage adapter. Leave floor plans, database migrations, rendering and WebSocket responses intact.
- Share fixture setup, process cleanup and consent tests. Keep each test’s state and actions independent. Verify the embedded shell assets against their original bytes, recognize both supported Cargo output layouts and keep shared launchers visible in the API inventories.

## Impact

The changes affect the Rust gateway, its tests, test tooling and generated API inventories. They add no dependency, public route or database migration. The retired TypeScript gateway and the live service stay unchanged.

[Verification and limits](verification.md) explains the measurements, regression tests and source review differences.
