## ADDED Requirements

### Requirement: Offline repository route checks use a verified Git executable

The runner SHALL supply the same verified Git copy to the nine specifically reviewed repository cases and the existing two worktree cases. It SHALL preserve a read-only root, disabled networking, and non-executable writable storage.

#### Scenario: An approved local repository case runs

- **WHEN** a listed suite and exact case are selected
- **THEN** the runner SHALL verify the copied executable and bind it read-only at /usr/bin/git
- **AND** a local commit and worktree creation SHALL succeed inside the private temporary directory

#### Scenario: Another test runs in the same batch

- **WHEN** the suite or the test name differs from the approved pairs
- **THEN** the runner SHALL omit the Git executable and Git-specific configuration for that test

#### Scenario: The executable changes after library discovery

- **WHEN** a listed case is prepared with an altered copy
- **THEN** command preparation SHALL fail before the test runs
