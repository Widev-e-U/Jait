## ADDED Requirements

### Requirement: Independent provider usage checks

The Rust gateway SHALL refresh supported gateway profiles and configured backends independently.

#### Scenario: Another provider is slow

- **WHEN** a usage refresh starts for multiple profiles and one provider is still responding
- **THEN** the other provider checks proceed and their profile-scoped results are available as soon as each check finishes

#### Scenario: Several checks need credentials at the same time

- **WHEN** a provider usage check needs local credentials and the filesystem worker is busy
- **THEN** the check waits for capacity within its refresh deadline and releases the worker before calling the provider

### Requirement: Fresh observations on manual refresh

A manual profile check SHALL bypass settled provider refresh results and use the latest stored observations after the check.

#### Scenario: A provider returns a new quota window

- **WHEN** a manual usage refresh returns a new quota window for a profile whose last reset has passed
- **THEN** the profile shows the provider's new utilization and reset time
- **AND** subsequent aggregate summaries use the new observation and current refresh diagnostic

#### Scenario: The provider rejects a usage check

- **WHEN** a provider usage request fails
- **THEN** the profile includes a refresh error alongside its last known quotas
