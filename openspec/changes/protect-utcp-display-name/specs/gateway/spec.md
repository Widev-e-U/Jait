## ADDED Requirements

### Requirement: Preserve saved manual display names

Plain add staging SHALL reject replacement unless the stored target name exactly matches the proposed ID.

#### Scenario: An ambiguous target

- **WHEN** the owner targets a manual with a different, missing or malformed name
- **THEN** reject before prompting and preserve file bytes

#### Scenario: Name changes while waiting

- **WHEN** the saved name changes after individual approval and before locked validation
- **THEN** discard the candidate without saving or connecting

#### Scenario: Matching target

- **WHEN** the owner approves an otherwise eligible unchanged target with a matching name and an unrelated row has a custom name
- **THEN** allow staging only and keep writes disabled
