## ADDED Requirements

### Requirement: Bound the proposed manual identifier without truncation

The plain manual staging path SHALL reject an identifier longer than 64 characters before any approval request and SHALL preserve the full identifier on eligible proposals.

#### Scenario: Two proposals share the entire stored identifier

- **GIVEN** an active local owner chat and a saved manual with a 64-character identifier
- **WHEN** the owner proposes either of two distinct 65-character identifiers starting with that identifier
- **THEN** neither proposal registers or announces a consent request
- **AND** the stored file remains byte-for-byte unchanged

#### Scenario: The exact identifier is approved once

- **GIVEN** the same unchanged manual and an otherwise eligible replacement
- **WHEN** the owner proposes the exact 64-character identifier
- **THEN** the preview names the same manual and template and indicates replacement
- **AND** another user cannot decide and the original owner can approve only once
- **AND** locked validation returns the exact reviewed candidate without writing or connecting

#### Scenario: Ownership changes after approval

- **GIVEN** a pending replacement approved by the original owner
- **WHEN** the stored target changes owner before the commit lock is acquired
- **THEN** locked validation rejects the candidate and preserves the changed file
