## ADDED Requirements

### Requirement: Batch native review under one admission
A native review SHALL build its requested suites once and retain exclusive use of the shared executables until all selected suites have finished.

#### Scenario: Another command waits
- **WHEN** another gateway command arrives after review compilation
- **THEN** the review runs its suites serially with two test threads without another queue wait and with a separate three-minute limit for each executable

#### Scenario: Evidence is incomplete
- **WHEN** compilation, discovery or execution fails, times out or is interrupted, an exact passing case is missing, or reviewed sources change
- **THEN** the review cannot pass and its diagnostics distinguish incomplete execution from failed tests

### Requirement: Independent contract audits
Coverage and interface checks SHALL use a locked package and build target independent of gateway compilation while retaining full contract test coverage.

#### Scenario: The gateway queue is occupied
- **WHEN** a caller requests coverage or interface verification while a gateway command holds the lock
- **THEN** the audit can run independently with its existing arguments, output paths and success or failure behavior

### Requirement: Focused provider verification
Provider usage helpers SHALL be testable inside the existing providers package.

#### Scenario: Run usage tests
- **WHEN** a developer runs focused usage tests in the providers package
- **THEN** they run without compiling the main gateway and existing gateway module paths remain usable

#### Scenario: Focused provider tests during a gateway build
- **WHEN** the developer selects just the providers library with an optional test filter
- **THEN** the tests use an independent target and lock, and broader selections keep normal gateway admission
