## ADDED Requirements

### Requirement: Recover from WebView process loss
Android Jait SHALL handle renderer loss without an uncontrolled restart loop.

#### Scenario: First loss
- **WHEN** Android kills the renderer or the renderer crashes
- **THEN** Jait removes the unusable view and recreates the active screen once

#### Scenario: Repeated failure
- **WHEN** the replacement renderer fails within 30 seconds
- **THEN** Jait waits for the user to retry

#### Scenario: Closing
- **WHEN** renderer loss occurs while the activity is finishing
- **THEN** Jait does not reopen it
