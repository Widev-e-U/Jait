## ADDED Requirements

### Requirement: Offline route commands use exact immutable fixtures

The runner SHALL expose only the graph extractor, maintenance Bun or simulated SSH command belonging to the selected route case and SHALL verify each copy against the frozen manifest. The test SHALL check its expected path and compiled bytes. Writable directories SHALL stay non-executable and the network SHALL remain disconnected.

#### Scenario: An approved fixture runs

- **WHEN** a listed test starts
- **THEN** its command SHALL retain the existing bytes and expected results
- **AND** ordinary local runs SHALL still create an isolated command when no offline path is supplied

#### Scenario: The test name or command differs

- **WHEN** another suite or case name is selected
- **THEN** the runner SHALL omit the command and its environment variable
- **AND** preparing a listed test with an altered fixture SHALL fail before launch
