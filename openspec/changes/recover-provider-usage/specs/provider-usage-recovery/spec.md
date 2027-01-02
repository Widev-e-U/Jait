## ADDED Requirements

### Requirement: Isolated provider refresh

The Rust gateway SHALL check the selected profile without accessing another account or sending a model prompt.

#### Scenario: Muse has a registry installation

- **WHEN** a signed-in Muse profile has an installed registry binary and the host launcher cannot run in the profile
- **THEN** the gateway reads the installed binary's usage JSON in the isolated account and records its allowance

#### Scenario: Vibe billing is delayed

- **WHEN** the first Vibe account read returns no budget and a second read in the same session returns an allowance
- **THEN** the gateway saves the reported utilization and reset time within the refresh deadline

#### Scenario: Claude's cached access token has expired

- **WHEN** Claude Code renews the selected profile's expired credentials during a check
- **THEN** the gateway uses the replacement access token and saves the returned windows
- **AND** if the session cannot be renewed the saved limits remain visible with a sign-in message

### Requirement: Reliable Ollama observations

The gateway SHALL use a supported Ollama quota source and preserve account and credential boundaries.

#### Scenario: The usual usage channel is unavailable

- **WHEN** the selected Ollama connection has an available alternative quota source
- **THEN** the gateway reads valid quota data without forwarding cloud credentials to a daemon or bypassing rate limits

#### Scenario: Balance replaces older limits

- **WHEN** a complete balance response omits a previous exhausted window
- **THEN** the old window is removed and provider-reported deadlines are preserved

### Requirement: Independent recovery in the Usage modal

A manual refresh SHALL preserve the latest saved usage on failure and clear a warning only when the corresponding check recovers.

#### Scenario: Several profiles recover independently

- **WHEN** several profiles have old warnings and a manual refresh succeeds for some while another check fails
- **THEN** each success displays its own latest values without a warning
- **AND** a failure still shows the latest saved measurements and a refresh issue

#### Scenario: An account changes during a retry

- **WHEN** a refresh fails after a saved profile changes to a different account
- **THEN** the modal shows the current error without copying observations from the previous account
