## ADDED Requirements

### Requirement: Responsibility webhook identifier integrity

The Rust responsibility webhook SHALL reject item or revision identifiers containing an embedded NUL before admitting the event.

#### Scenario: An event has an embedded NUL

- **GIVEN** an active webhook and a valid token
- **WHEN** an otherwise valid event has an embedded NUL in its item or revision
- **THEN** the gateway returns HTTP 400 and stores no event

#### Scenario: A valid opaque revision is delivered twice

- **GIVEN** an active webhook and a valid token
- **WHEN** the same valid event with an opaque Unicode revision is delivered twice
- **THEN** the gateway acknowledges both deliveries and stores a single event
