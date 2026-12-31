## ADDED Requirements

### Requirement: Prevent caching saved plan reads
The gateway SHALL send Cache-Control no-store for repository plan lists and individual plan reads, including denials.

#### Scenario: An owner reads plans
- **WHEN** an owner reads an empty or populated list or a saved plan
- **THEN** the successful response forbids storage and preserves the plan data

#### Scenario: A reader lacks access
- **WHEN** an anonymous or foreign reader requests a list or plan
- **THEN** the response forbids storage and preserves the 401 or 404 status respectively

#### Scenario: An owner checks response metadata
- **WHEN** an owner sends HEAD to the repository list or individual plan
- **THEN** the gateway SHALL return the GET status and storage policy with an empty body and leave the saved plans unchanged
