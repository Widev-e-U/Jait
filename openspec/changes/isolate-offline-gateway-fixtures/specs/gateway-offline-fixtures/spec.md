## ADDED Requirements

### Requirement: Offline test commands stay immutable

The matrix SHALL expose each test command only to the exact case that needs it, using a checked read-only copy while preserving no-execute writable directories and network isolation.

#### Scenario: An update or Graphify probe runs

- **WHEN** the node update or boot services case runs
- **THEN** its original stub SHALL return the pinned version for the expected request and reject invalid arguments
- **AND** other cases SHALL receive neither command

#### Scenario: The command has changed

- **WHEN** the script digest differs from the frozen source manifest
- **THEN** the matrix SHALL fail before executing the case

### Requirement: Credential reconnect respects the server slot

The reconnect fixture SHALL run one gateway and a mock primary with a private test home.

#### Scenario: Primary rotates the registered credential

- **WHEN** the mock primary registers a node, supplies a new credential and closes the socket
- **THEN** the node SHALL reconnect with that credential and repeat registration using its original identity
- **AND** the stored file SHALL retain mode 0600

### Requirement: Offline worktrees use an immutable Git executable

The runner SHALL verify the system Git executable and expose a read-only copy at the normal system path only to the two Git-dependent tests. Git SHALL stay separate from the verified Cargo executable set.

#### Scenario: The gateway starts with an empty environment

- **WHEN** a team thread prepares its isolated worktree or the outbound file service exercises Git
- **THEN** the fixture SHALL find Git without inheriting the host environment
- **AND** unrelated tests SHALL have no Git executable mounted

#### Scenario: The executable is unsafe or changed

- **WHEN** Git is a symlink, is writable by other users, has an unexpected owner or no longer matches the recorded digest
- **THEN** verification SHALL fail

### Requirement: The terminal test measures the device

The owner-only terminal test SHALL read the actual terminal dimensions after a resize without relying on inherited shell dimensions.

#### Scenario: The terminal inherited the original width

- **WHEN** the owner resizes from 120 to 100 columns
- **THEN** the test SHALL require the terminal to report 30 rows and 100 columns
- **AND** it SHALL keep all checks for unauthorized input and output

### Requirement: The stream test uses an advertised tool

The isolated chat fixture SHALL wait for its owner subscription and use Ask mode with the existing read-only file listing call.

#### Scenario: An owner starts a read-only chat turn

- **WHEN** the model receives the permitted file listing tool
- **THEN** the owner SHALL receive tool.call for file.list, message.delta with the model text and chat.deleted after deletion
- **AND** the foreign client SHALL receive none of those events
