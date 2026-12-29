## ADDED Requirements

### Requirement: Match the responsibility completion contract for Unicode text

The Rust gateway SHALL apply the reference service limits of 12,000 code points for trimmed results, 4,000 for untrimmed notes and 1,500 for each trimmed question without changing the execution or handoff authority.

#### Scenario: An authorized completion is within the limits

- **WHEN** a current claim returns text at the three limits, including supplementary characters
- **THEN** accept the complete text with the original trimming rules and record the authorized handoff exactly once

#### Scenario: A field is one code point over its limit

- **WHEN** the result, note or a later peer question exceeds its limit by one code point
- **THEN** reject the result with no persisted checkpoint change, activity or child request
- **AND** count combining marks separately

#### Scenario: A well-sized outcome is unauthorized

- **WHEN** a superseded claim or a request to an unauthorized peer has valid text lengths
- **THEN** refuse completion without changing the checkpoint or publishing handoffs
