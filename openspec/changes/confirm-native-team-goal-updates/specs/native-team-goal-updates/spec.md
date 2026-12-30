## ADDED Requirements

### Requirement: Confirm saved Team Chat goal changes

The Rust gateway SHALL acknowledge a Team Chat goal or milestone update only after verifying the authorized room update and committing its transaction. An unconfirmed write SHALL return the existing private operation failure and roll back effects from that attempt.

#### Scenario: An attempted completion leaves the goal active

- **WHEN** an authorized caller completes a Team Chat goal and the database counts an update while the saved room retains the active goal
- **THEN** return a failure and keep the goal open for an authorized retry

#### Scenario: A milestone update is rewritten

- **WHEN** a counted room update leaves a different milestone state before commit
- **THEN** restore the prior room and roll back any follow-up created by the attempt

#### Scenario: An authorized retry saves the intended state

- **WHEN** the current authorized caller saves the requested goal or milestone after a failed attempt
- **THEN** return the usual success response after the saved state is confirmed and committed

#### Scenario: The caller or revision is invalid

- **WHEN** a foreign caller requests an update or a milestone update names a superseded goal revision
- **THEN** return the existing denial and preserve the authorized room state
