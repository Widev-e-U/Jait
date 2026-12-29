## ADDED Requirements

### Requirement: Record verified Question HTTP ownership behavior

The source-row comparison SHALL require a current verified source fingerprint and fresh evidence from the Question HTTP contracts and composed Rust gateway.

#### Scenario: An authenticated caller encounters an unowned pending request

- **WHEN** the matched fixtures list, submit an answer to, or cancel the unowned request
- **THEN** Rust leaves the request hidden and pending without delivering a resolution
- **AND** the TypeScript fixture records its existing listing and resolution behavior
- **AND** the existing owned-request contracts and both private-event exclusions still pass
