## ADDED Requirements
### Requirement: Share compatible local Rust deployments
The local deploy command SHALL share a pending deployment within one checkout when target, verification and build settings agree, and SHALL report the final result to all participants.

#### Scenario: Pending requests
- **WHEN** several compatible requests arrive before snapshotting
- **THEN** one run snapshots the latest checkout and reports one outcome

#### Scenario: Active snapshot
- **WHEN** a compatible request arrives after snapshotting starts
- **THEN** it shares the active result only if its source digest matches
- **AND** changed requests wait for a shared follow-up

#### Scenario: Distinct options
- **WHEN** a caller requests different verification or activation settings
- **THEN** it runs separately

#### Scenario: Failed activation
- **WHEN** activation fails after handoff
- **THEN** all joined commands fail with the shared evidence location
