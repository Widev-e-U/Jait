## ADDED Requirements

### Requirement: Check the active gateway before a release

The release script SHALL run Rust gateway tests, non-gateway workspace tests, workflow checks and a native browser integration check before modifying versions or publishing.

#### Scenario: An active gateway test fails

- **WHEN** a required check exits unsuccessfully
- **THEN** the release stops before editing the versions, committing or pushing

#### Scenario: The workspace suite runs

- **WHEN** a release or CI invokes workspace tests
- **THEN** the web and shared client tests run without collecting tests from the retired gateway

#### Scenario: The browser check runs

- **WHEN** the release verifies the native browser
- **THEN** a fresh Chromium instance loads an isolated local page and the Rust browser controls exercise it
- **AND** a missing browser or a missing test fails the check

#### Scenario: A dry run is requested

- **WHEN** the release script runs in dry-run mode
- **THEN** it lists the release plan without starting tests, editing files, committing or pushing

### Requirement: Separate native CI from historical comparisons

Push and pull request workflows SHALL verify the native gateway without running the retired gateway test suites. Historical comparisons SHALL remain available by manual dispatch.

#### Scenario: An automatic check runs

- **WHEN** a pull request or push matches the gateway workflows
- **THEN** native tests, interface drift checks and protections against lowering the saved baseline remain active
- **AND** native-only results do not count as comparison evidence

#### Scenario: An operator requests a comparison

- **WHEN** the historical workflows are explicitly dispatched
- **THEN** the original comparisons and evidence requirements remain available

#### Scenario: The paired terminal waits for a new selection

- **WHEN** the Rust API inventory reviews the terminal client's selection subscription
- **THEN** it tracks the scoped session GET with the revision query and its existing native test
- **AND** the automatic Rust checks run the paired terminal test

#### Scenario: A Rust test uses a live reference

- **WHEN** a Rust library test would invoke the historical TypeScript implementation
- **THEN** it runs only with the explicit reference test feature
- **AND** other tests in the same Rust module stay enabled by default

### Requirement: Preserve native behavior during release verification

Mandatory native tests SHALL verify the active implementation against current storage and permission boundaries. A failure SHALL remain blocking until fixed.

#### Scenario: An explicit repository device is selected

- **WHEN** a provider is requested for a Windows drive path
- **THEN** a non-Windows device cannot be selected, even by an explicit binding
- **AND** an incompatible binding never redirects to a different device

#### Scenario: An operator inspects or cancels an action

- **WHEN** the command line displays status or cancels a reset
- **THEN** status retains the expected banner and health semantics
- **AND** an unconfirmed reset cannot stop a process or remove data

#### Scenario: A test needs owned or private state

- **WHEN** tests exercise worker histories, saved devices, private provider turns or local message delivery
- **THEN** the fixtures provide the necessary state without weakening production isolation

#### Scenario: An encrypted device message arrives

- **WHEN** a gateway sends a local fixture message to a device using its published destination key
- **THEN** the matching recipient can authenticate and read the message
- **AND** an incorrect sender or destination and a modified message are rejected
- **AND** the wire format and the requirement to verify the message before decryption stay unchanged

#### Scenario: An existing Matrix room history is restored

- **WHEN** a device imports a Matrix export and restores the saved reaction
- **THEN** the gateway reads the export and preserves its session ID and metadata
- **AND** signed room keys must have a valid signature and the expected length
- **AND** existing local backup exports remain readable

#### Scenario: An existing required Rust test moves to a different module

- **WHEN** a required test has the same behavior and a new fully qualified module path
- **THEN** the runner emits the complete name required by the existing validation list
- **AND** a missing, ignored or failing test still fails validation
- **AND** the existing reference records, verification statuses and coverage totals are unchanged

#### Scenario: An interactive shell test runs in the background

- **WHEN** an interactive Bash test runs in a terminal owned by the build runner
- **THEN** its shell cannot take control of or suspend the build terminal
- **AND** the test still verifies the prompt hook and descriptor cleanup

#### Scenario: Two devices share the first event in a room

- **WHEN** the sending device shares its current session before sending the first message
- **THEN** the receiving device can import the real signed session and read that message
- **AND** the claimed Ed25519 public key remains separate from the signature over the sender key
- **AND** a later export cannot read an earlier message

#### Scenario: The browser bridge receives commands

- **WHEN** a browser session starts and receives valid commands or malformed methods
- **THEN** the ready event precedes the command replies and each reply carries its original ID
- **AND** an unknown method is echoed exactly, including whitespace
- **AND** handler failures still use normalized error text
