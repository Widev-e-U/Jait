## ADDED Requirements

### Requirement: Report accepted steering that could not reach its turn

The Rust chat gateway SHALL identify accepted deferred steering that definitively did not reach delivery before its owning turn settled. It SHALL preserve the existing recap of delivered guidance and authority to read chat replay. It SHALL NOT turn unhandled steering into a new request without an explicit user action.

#### Scenario: An accepted steer loses a race with turn completion

- **WHEN** a chat turn settles before the provider can begin handling guidance already accepted for that turn
- **THEN** the gateway exposes the unhandled steer by its existing ID in the owning turn's stream before its terminal frame and in authorized replay
- **AND** the guidance does not appear as delivered or as a new user turn

#### Scenario: Guidance had already left the queue

- **WHEN** the provider delivery path began handling a steer, or the user explicitly withdrew it
- **THEN** the gateway does not report it as an unhandled steer solely because the turn has ended

#### Scenario: A reconnecting device reviews the outcome

- **WHEN** an authorized device replays the ended chat turn
- **THEN** it receives the same unhandled identifiers as the original stream
- **AND** a different user cannot retrieve the outcome

#### Scenario: A steer is rejected or retried

- **WHEN** steering targets a stale turn, is rejected at admission, or repeats an accepted ID
- **THEN** the gateway preserves the current rejection or idempotent response and does not create another settlement entry
