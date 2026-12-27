## ADDED Requirements

### Requirement: Check the active build independently of version
Local activation SHALL verify the running launcher and Rust selection against the intended deployment after health succeeds and SHALL fail and restore the previous configuration on a mismatch.

#### Scenario: An older executable has the same version
- **WHEN** a launcher update restarts a Rust gateway with a healthy older binary
- **THEN** activation fails and restores the previous service configuration

#### Scenario: TypeScript stays active
- **WHEN** a launcher update retains TypeScript but loses either configured Rust path
- **THEN** activation fails even though the current backend is healthy

#### Scenario: A newer release was staged
- **WHEN** restarting an active Rust gateway selects a newer verified staged release
- **THEN** the launcher accepts the executable chosen by the switcher and rejects an older fallback

#### Scenario: Rust deployment preserves TypeScript
- **WHEN** a Rust deployment requests TypeScript as the active backend
- **THEN** success requires the planned launcher, TypeScript backend and configured Rust release

#### Scenario: Standalone TypeScript
- **WHEN** a service has no Rust switcher
- **THEN** the matching healthy TypeScript launcher can activate without Rust

#### Scenario: Release checkout shares a deployment directory
- **WHEN** a checkout links its deployment directory to the project’s existing deployment directory
- **THEN** both controllers use the physical directory for activation and service paths, and activation still checks the verification proof
