## ADDED Requirements

### Requirement: Only the latest verified local Rust build can start
Local deployment and switching SHALL select only the most recent verified Rust publication, including after a restart. They SHALL reject a downgrade even when versions match.

#### Scenario: An old plan is replayed
- **WHEN** an earlier Rust plan is activated, published or requested for rollback
- **THEN** the controller refuses before changing the service

#### Scenario: A switch follows an upgrade
- **WHEN** a newer Rust release has been verified and published
- **THEN** a switch or restart uses that build even with a stale service path and ignores prepare-only builds

#### Scenario: Latest binary cannot start
- **WHEN** the latest publication is invalid, missing or fails startup
- **THEN** TypeScript remains available and an older Rust binary cannot start

#### Scenario: A launcher update loses Rust settings
- **WHEN** a managed launcher has no verified Rust selection
- **THEN** it cannot start an unmanaged fallback as Rust

#### Scenario: An upgrade from a legacy launcher fails
- **WHEN** installing the first latest-only launcher fails after publication
- **THEN** recovery starts TypeScript without exposing the legacy Rust fallback

#### Scenario: A switch is unavailable
- **WHEN** there is no eligible publication
- **THEN** the app menu and the recovery page disable the Rust switch
