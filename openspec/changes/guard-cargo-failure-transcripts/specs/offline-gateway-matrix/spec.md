## ADDED Requirements

### Requirement: Keep captured failures out of inventory passes
The gateway inventory report SHALL ignore copied suite headings, test lines and success summaries in failure diagnostics and preserve completed test results outside them.

#### Scenario: Ignore a copied passing suite
- **WHEN** a failed test prints a suite header, a passing test and an ok summary before the failure report ends
- **THEN** the missing binary receives no pass and the original failure is retained

#### Scenario: Keep subsequent genuine suites
- **WHEN** a new binary starts after the failed suite summary
- **THEN** completed results in the new binary are recorded and the original run exit remains unsuccessful

#### Scenario: Reject truncated evidence
- **WHEN** captured success output is followed by the end of the log without a failed suite summary
- **THEN** the unfinished suite and the copied suite receive no pass
