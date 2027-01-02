## ADDED Requirements

### Requirement: Release private test executables after verification
The Linux matrix runner SHALL release only the private executables it verified
for a successful batch, after it writes the verified report.

#### Scenario: Completed batch
- **WHEN** a managed batch passes all cases and integrity checks and saves its verified report
- **THEN** the runner removes its unchanged private executable copies and keeps the inputs, case logs, report, sources and compiler cache

#### Scenario: Failed or unverified batch
- **WHEN** a case, integrity check or final report write fails
- **THEN** the runner leaves the copies available for diagnosis

#### Scenario: Protected or changed output
- **WHEN** a batch is pinned or its private output is linked, replaced, extended or outside the managed workspace
- **THEN** the runner skips immediate removal and preserves the verified result

### Requirement: Protect active and unwritable output during routine cleanup
Project cleanup SHALL preserve output it cannot safely remove and SHALL stop if activity cannot be established.

#### Scenario: Mixed ownership
- **WHEN** an expired build contains a directory without write or search access
- **THEN** cleanup keeps that build intact and may remove other eligible output

#### Scenario: Restricted helper
- **WHEN** a restricted process cannot be inspected
- **THEN** cleanup proceeds only for recognized system helpers or the installed gateway document worker with its expected parent and data paths
