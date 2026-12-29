## ADDED Requirements

### Requirement: Batch focused checks
The verification tool SHALL group compatible library filters and isolated contract cases in one invocation per cache and require passing evidence for every requested selection.

#### Scenario: Chat and steering change together
- **WHEN** a caller requests recovery and steering with two library filters
- **THEN** the tool runs one library command and one isolated contract command and fails on a missing match or failed process

### Requirement: Run isolated cases concurrently
The matrix runner SHALL compile the union once, protect copies with the shared queue, release it before running up to four isolated offline tests and verify every case and copied binary.

#### Scenario: Several cases use one suite
- **WHEN** a batch requests different cases from the same test binary
- **THEN** each uses its own container and log and any failed, ignored, absent or substituted result fails the batch

#### Scenario: The source or executable changes
- **WHEN** the frozen inputs or copied executable digests no longer match the batch
- **THEN** the runner rejects the results

### Requirement: Detect stale reviews
The review check SHALL report affected review items and files before final verification without updating review evidence.

#### Scenario: Other work changes an input
- **WHEN** the reviewed source changes during the batch
- **THEN** the check identifies the affected items and blocks acceptance until fresh evidence is available

### Requirement: Independent monitor checks
The gateway SHALL preserve the background command monitor API and behavior while letting focused execution library tests use an independent cache and lock.

#### Scenario: Another build owns the gateway queue
- **WHEN** a caller selects only the execution library tests
- **THEN** the tests use the execution package without compiling the gateway or changing its build outputs

#### Scenario: A caller adds a workspace selector
- **WHEN** a command could select additional packages
- **THEN** it retains ordinary gateway queue admission
