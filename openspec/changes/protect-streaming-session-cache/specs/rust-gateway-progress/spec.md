## ADDED Requirements

### Requirement: Prevent storage of streaming session lists

The Rust gateway SHALL return Cache-Control private, no-store on successful GET /api/sessions/streaming responses.

#### Scenario: An account has an active turn
- **WHEN** an authenticated owner lists streaming sessions
- **THEN** the gateway returns 200 with only owned active IDs and forbids storage

#### Scenario: Another account has no active turns
- **WHEN** an authenticated user without active turns requests the same URL
- **THEN** the gateway returns 200 with an empty sessionIds array and forbids storage

#### Scenario: The active turn completes
- **WHEN** the owner lists sessions after the only active turn finishes
- **THEN** the successful list is empty and still forbids storage

### Requirement: Check fresh-chat isolation with an invited account

The isolated binary fixture SHALL exercise normal registration and session access controls.

#### Scenario: An invited account searches a foreign fresh chat
- **WHEN** a second account attempts registration without an invitation
- **THEN** registration returns 403
- **AND** registration with an owner-issued invitation succeeds
- **AND** searching the owner's fresh chat with the second account returns 404

### Requirement: Diagnose queued delivery privately

The isolated cross-chat test SHALL retain its eight-second delivery deadline and classify a timeout without disclosing stored payloads.

#### Scenario: No queued provider request arrives
- **WHEN** the delivery deadline expires after cancellation
- **THEN** the test fails and reports only runtime state, queue length and a fixed failure category
- **AND** unavailable evidence produces a generic category
