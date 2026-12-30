## ADDED Requirements
### Requirement: Preserve disabled UTCP targets
Rust SHALL refuse staged replacement of a disabled manual or a target with a malformed enabled flag before consent and under the commit lock.
#### Scenario: Disabled at submission
- **WHEN** an authenticated owner proposes replacing a disabled target
- **THEN** no consent request is queued and storage is unchanged
#### Scenario: Disabled after approval
- **WHEN** the target becomes disabled while the approved candidate waits for the lock
- **THEN** validation rejects the candidate without writing
#### Scenario: Enabled control
- **WHEN** a matching unchanged target has enabled set to true or omitted and passes all existing checks
- **THEN** it remains eligible for private staging only
