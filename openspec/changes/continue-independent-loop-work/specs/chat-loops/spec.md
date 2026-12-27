## ADDED Requirements

### Requirement: Check for independent work before parking
Running loop instructions SHALL direct the agent to check the authorized goal for independent work before waiting on a tracked execution in both steering modes.

#### Scenario: An independent task is available
- **WHEN** a long test yields and a separate read-only comparison can proceed
- **THEN** instructions direct the agent to perform the comparison while keeping test inputs stable and omit waitForExecution while work remains

#### Scenario: Only dependent work remains
- **WHEN** every remaining action requires a tracked result
- **THEN** instructions direct the agent to explain the dependency in the summary and wait for that execution without polling or restarting it

#### Scenario: A loop is paused
- **WHEN** a terminal completes after the user pauses the loop
- **THEN** the loop stays paused
