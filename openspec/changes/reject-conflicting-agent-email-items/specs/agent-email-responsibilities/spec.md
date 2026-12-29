## ADDED Requirements

### Requirement: Consistent evidence for repeated inbox message identifiers

The native email responsibility source SHALL reject a snapshot containing conflicting evidence for an eligible message identifier.

#### Scenario: An inbox snapshot contains two conflicting copies

- **WHEN** two eligible copies of a message identifier project different evidence
- **THEN** the snapshot is unavailable in either response order
- **AND** the existing cursor is preserved without ingesting work from the snapshot

#### Scenario: A valid inbox snapshot follows a conflict

- **WHEN** a later snapshot includes identical copies of the same eligible message
- **THEN** the source processes them as one item and can advance the saved cursor
