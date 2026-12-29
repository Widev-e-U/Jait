## ADDED Requirements
### Requirement: Independent focused tests
The runner SHALL let opted-in native Linux gateway library filters reuse Cargo output and execute isolated copies outside build admission.

#### Scenario: Concurrent filters
- **WHEN** two compatible requests overlap
- **THEN** the second can reuse the first compilation and finish while the first test is running

#### Scenario: Changed input or failure
- **WHEN** a source changes or a build fails
- **THEN** Cargo checks freshness again and a failed build cannot launch an old test

#### Scenario: Compatibility
- **WHEN** a command is unfiltered, nested or outside the experiment
- **THEN** the original runner behavior applies
