## ADDED Requirements

### Requirement: Registry checks use a private read-only npm fixture

The offline runner SHALL give only the exact registry test a verified read-only npm command separate from the node update command. The container SHALL have no network and writable storage SHALL stay non-executable.

#### Scenario: An owner checks the current release

- **WHEN** the registry case runs with the three expected arguments
- **THEN** the command SHALL return the compiled version preceded by a UTF-8 byte order mark
- **AND** the route test SHALL retain its unauthenticated denial and authenticated response assertions

#### Scenario: The caller or command differs

- **WHEN** the case or suite differs
- **THEN** the registry command and its environment variable SHALL be absent
- **AND** a modified fixture, unexpected path or incorrect arguments SHALL fail before a successful lookup

#### Scenario: The node and gateway checks share a batch

- **WHEN** both commands are prepared
- **THEN** the runner SHALL keep separate command copies and each SHALL preserve its own response
