## ADDED Requirements

### Requirement: Match the reviewed interface test exactly
A public interface SHALL require the reviewed test name and reviewed Rust test file together in a mapped entry before it can earn green credit.

#### Scenario: Similar name or path
- **WHEN** only a longer test name or a file path contains the reviewed name
- **THEN** the interface receives no credit

#### Scenario: Same name in an unrelated file
- **WHEN** the mapped file is absent from the review or only another file declares the named test
- **THEN** the interface receives no credit

#### Scenario: Multiple mapped tests
- **WHEN** one of several entries exactly matches the current reviewed file and declared test
- **THEN** that entry satisfies the mapping check and all other review requirements still apply

#### Scenario: Private event
- **WHEN** the reviewed advantage test is present without a distinct mapped exclusion test
- **THEN** the event receives no credit and remains private
