## ADDED Requirements

### Requirement: Reuse the selected validation snapshot
An unnamed refresh SHALL use the configured validation run or the existing local default and report measured Cargo reuse. Every refreshed snapshot SHALL remain exclusively locked until verification finishes.

#### Scenario: Another edit in a named stream
- **WHEN** a caller refreshes twice with one configured validation run
- **THEN** the same source root and private target are used and changed source is refreshed

#### Scenario: Explicit selection or conflict
- **WHEN** the caller selects a name explicitly
- **THEN** it takes precedence over the environment and a busy, unsafe or invalid selection fails before source changes

#### Scenario: Existing frozen and live modes
- **WHEN** a caller selects an existing frozen source or omits both source flags
- **THEN** the runner preserves the selected source and retains its integrity checks

#### Scenario: An embedded input outside the Rust package changes
- **WHEN** a gateway build embeds a service table, test fixture or bundled skill from outside its Rust workspace
- **THEN** the matrix input hashes include that file and verification rejects unrecorded changes

### Requirement: Focused native package tests
Node command and prompt library tests SHALL run independently of the gateway application while preserving externally observable behavior.

#### Scenario: Local test iteration
- **WHEN** the exact library test invocation selects either package with an optional filter
- **THEN** the runner uses a checkout-specific target with a dedicated lock and a broader invocation keeps normal queue admission

#### Scenario: Shared library target alias
- **WHEN** a checkout's dedicated library test target points to another directory through a symbolic link
- **THEN** the focused test stops before writing through that link or starting Cargo

#### Scenario: Existing callers
- **WHEN** the gateway resolves a prompt or pairs a node
- **THEN** prompt assets and selection, URL restrictions, credential parsing and interactive sign-in retain their existing behavior

### Requirement: Preserve guarded checks during binary tests
A metadata-only check that inherits the same executable rustc guard from the artifact helper SHALL use the normal compiler-only path. All heavyweight gateway compiles SHALL remain serialized.

#### Scenario: Explicit project guard
- **WHEN** a caller supplies the identical project guard while a test holds the binary queue
- **THEN** a metadata-only check can run and another build must wait

#### Scenario: Unrecognized or disabled wrapper
- **WHEN** a different wrapper, conflicting setting or disabled guard is present, or the expected guard is missing, non-executable, a directory or a symlink
- **THEN** the check retains full command admission

### Requirement: Isolated dependency cache experiment
The benchmark SHALL compare matching source and compiler settings in independent target directories without changing global compiler configuration.

#### Scenario: A new source root
- **WHEN** the benchmark reuses the local cache from a different source root
- **THEN** the gateway still goes through its compiler guard and the record distinguishes cache hits, compilation, queue time and test outcomes
