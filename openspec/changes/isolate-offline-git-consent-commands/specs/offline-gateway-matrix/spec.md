## ADDED Requirements

### Requirement: Offline Git consent commands remain scoped to their case

The runner SHALL provide a verified Git program and only the selected immutable wrapper to each of the two consent tests. Networking SHALL remain disabled and private writable storage SHALL remain non-executable.

#### Scenario: An owner grants forge access

- **WHEN** the forge fixture receives its synthetic owner token
- **THEN** it SHALL return the original simulated response and record arguments and body in the isolated home
- **AND** an invalid token SHALL still be rejected

#### Scenario: A local repository simulates a fetch and pull

- **WHEN** the exact expected requests specify the required HTTPS-only protocol
- **THEN** the wrapper SHALL record them and use only the local remote-tracking ref for the fast-forward
- **AND** other fetch, pull and push invocations SHALL fail without contacting a remote

#### Scenario: Tests are unrelated or assets change

- **WHEN** the case or suite differs
- **THEN** that wrapper SHALL be absent
- **AND** altered fixture bytes SHALL fail validation before launch
