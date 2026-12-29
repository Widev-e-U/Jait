## ADDED Requirements

### Requirement: Prepare and apply an exact reviewed project skill reversal

The Rust gateway SHALL allow the owner of an active local project to prepare a reversal of an applied project skill proposal while the recorded applied revision remains current. The gateway SHALL present the original proposal reference and exact current and proposed contents. The existing authenticated review decision SHALL govern publication. Publication SHALL preserve unrelated files and record the result.

#### Scenario: An owner reviews the previous skill version

- **GIVEN** an applied project skill proposal is still the current revision
- **WHEN** the project owner requests a reversal from an authorized chat in the same project
- **THEN** prepare a pending proposal that restores the exact previous text and references the original revision
- **AND** change the skill only after the owner approves the reversal

#### Scenario: The skill or authority changes before restoration

- **WHEN** another revision supersedes the applied proposal, the file no longer matches the reviewed contents or the project or caller lacks the original authority
- **THEN** refuse the affected preparation or publication
- **AND** leave existing files intact

#### Scenario: A reversal is retried after interruption

- **WHEN** preparation or an approved reversal publication is retried
- **THEN** reuse the same pending reversal or complete the same authorized publication where its prerequisites still hold
- **AND** preserve any intervening revision and report a conflict if the prerequisites no longer hold
