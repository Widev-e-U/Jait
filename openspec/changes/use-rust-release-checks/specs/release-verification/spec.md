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
