## ADDED Requirements

### Requirement: Focused gateway executable build

The repository gateway build command SHALL build the gateway executable and its dependencies.

#### Scenario: Build the gateway locally

- **WHEN** a developer runs `bun run build:gateway:rust`
- **THEN** Cargo builds the `jait-gateway` executable
- **AND** Cargo skips the unrelated utility executables

#### Scenario: Build the full workspace

- **WHEN** CI or a developer runs the general Rust runner in build mode with workspace selection
- **THEN** Cargo builds every workspace package and executable

### Requirement: Independent workspace verification

An extracted package SHALL support focused Cargo checks and tests without compiling the gateway application.

#### Scenario: Test an extracted package

- **WHEN** a developer selects the extracted package for testing
- **THEN** Cargo compiles and tests that package and its dependencies
- **AND** gateway callers retain their existing module paths


### Requirement: Workspace source fingerprints for gateway snapshots

A gateway binary snapshot SHALL record the workspace crate sources used by the build.

#### Scenario: An extracted source changes during a snapshot build

- **WHEN** a workspace crate source changes while Cargo builds the gateway snapshot
- **THEN** the snapshot worker rejects publication


### Requirement: Independent build tools

Gateway packaging, setup, ACP launcher, and evaluation replay commands SHALL build independently of the gateway application.

#### Scenario: Build a utility command from the workspace

- **WHEN** a developer selects a moved utility by its existing binary name
- **THEN** Cargo builds that utility and its dependencies without compiling `jait-gateway`
- **AND** the utility keeps its existing arguments and behavior

#### Scenario: Build the gateway executable

- **WHEN** a developer selects the gateway executable by its existing binary name
- **THEN** Cargo excludes the build-tools package

### Requirement: Incremental local gateway rebuilds

The focused local gateway dev build SHALL reuse compiler results across edits
on the measured 12 GiB host while respecting explicit resource settings.

#### Scenario: Rebuild after a gateway edit

- **WHEN** a developer runs the focused gateway dev build in a 12 GiB terminal with default settings
- **THEN** the runner enables incremental compilation with at most two compiler jobs
- **AND** keeps the selected toolchain, shared target directory and queue admission

#### Scenario: Preserve memory safeguards

- **WHEN** the limit is below 12 GiB or a non-focused build runs below 16 GiB
- **THEN** the existing default disabling incremental compilation applies

#### Scenario: Respect resource overrides

- **WHEN** a developer sets an incremental or compiler job override
- **THEN** the runner honors that setting without enabling incremental compilation automatically for a higher job count
