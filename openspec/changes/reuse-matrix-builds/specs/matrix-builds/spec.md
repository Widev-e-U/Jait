## ADDED Requirements
### Requirement: Reusable isolated matrix builds
The matrix runner SHALL refresh a stable private snapshot and verify selected tests under a single exclusive lock when refresh is requested.
#### Scenario: Repeat an edit
- **WHEN** a caller requests refresh twice
- **THEN** both runs use the same private compiler target and refresh source inputs before testing
#### Scenario: Busy snapshot
- **WHEN** another verifier owns the snapshot
- **THEN** the runner fails before copying or compiling
#### Scenario: Existing snapshot
- **WHEN** the caller selects an existing frozen snapshot without refresh
- **THEN** the runner preserves its contents
