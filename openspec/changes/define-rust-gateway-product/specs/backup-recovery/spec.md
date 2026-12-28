## ADDED Requirements

### Requirement: Maintain encrypted, recoverable backup history

Jait SHALL automatically create encrypted incremental backups of authorized gateway data. Users SHALL be able to configure local and remote destinations and retention. Jait SHALL identify included and excluded data, preserve dependencies of retained recovery points and report failures without replacing the last known good recovery point.

#### Scenario: An incremental backup follows a baseline

- **WHEN** a user configures a destination and changes one conversation after the initial backup
- **THEN** store the changes incrementally under encryption and identify the complete set needed to restore that point
- **AND** report whether project files outside gateway storage are covered

#### Scenario: An older backup reaches its retention limit

- **WHEN** a retained recovery point still depends on an older backup
- **THEN** preserve that dependency or verify an equivalent replacement before pruning it

#### Scenario: A remote destination becomes unavailable

- **WHEN** a scheduled backup cannot reach the selected remote destination
- **THEN** report that destination's failure and last verified recovery point without silently sending data elsewhere

### Requirement: Verify integrity and actual recoverability

Jait SHALL check backup integrity and periodically test restoration in isolation. It SHALL distinguish the latest successful backup, integrity check and tested restore, including the scope and time of each result.

#### Scenario: A required increment is corrupt or missing

- **WHEN** verification detects a damaged or missing dependency
- **THEN** flag affected recovery points, identify any earlier usable alternative and leave live data untouched

#### Scenario: A recovery drill includes scheduled jobs

- **WHEN** an isolated restore loads gateway data including scheduled jobs and pending messages
- **THEN** verify representative records and their relationships without activating jobs, sending messages or changing production data
- **AND** report failures and untested areas without claiming full recovery

### Requirement: Restore selected data or migrate the whole gateway

Jait SHALL support selective restoration and full recovery on a replacement machine without relying on the original host. Before activation it SHALL preview conflicts, obtain approval for destructive changes, provide a rollback path and enforce current access and deletion rules.

#### Scenario: A user restores a single conversation

- **WHEN** the selected conversation references attachments and a newer version exists locally
- **THEN** show affected dependencies and conflicts before replacement and preserve unrelated conversations and settings

#### Scenario: An older backup contains permanently deleted information

- **WHEN** restored state predates a confirmed deletion or a revoked permission
- **THEN** reconcile later restrictions before enabling access, indexing or synchronization
- **AND** keep affected data isolated if those restrictions cannot be verified

#### Scenario: The original machine is lost

- **WHEN** a replacement machine has the authorized recovery material and a complete backup chain
- **THEN** restore and verify gateway-managed accounts, permissions, conversations, memories, agents, configuration and task state
- **AND** identify missing external dependencies and credentials requiring reauthorization without exposing secrets

#### Scenario: A planned move leaves both machines online

- **WHEN** the user switches execution to a verified replacement gateway
- **THEN** ensure only one gateway owns scheduled and pending work and reconcile uncertain actions before resuming
- **AND** retain a rollback path that avoids repeating completed actions

### Requirement: Protect affected project resources before changes

Jait SHALL assess change risk and automatically create or verify proportionate recovery points before modifying project resources. It SHALL cover affected files, uncommitted work, configurations, databases and other state within authorized storage, retention and budget limits. It SHALL reassess protection when scope or risk changes and preserve unrelated work during recovery.

#### Scenario: A small edit touches a file with uncommitted work

- **WHEN** an agent changes a label in a file with staged and unstaged user edits
- **THEN** preserve enough pre-edit state to reverse the agent's change without altering either set of user edits
- **AND** avoid copying unrelated project resources

#### Scenario: A refactor affects files outside version control

- **WHEN** a planned refactor would overwrite an untracked file and a local configuration containing credentials
- **THEN** include both in the recovery assessment and protect their existing contents only in authorized storage
- **AND** do not expose secrets in checkpoint reports or source control

#### Scenario: A deployment expands to include a database migration

- **WHEN** a deployment initially covered by file checkpoints now requires a destructive schema change
- **THEN** reassess the target, verify a consistent database recovery point and compatible configuration, and validate the recovery procedure before proceeding
- **AND** obtain the required confirmation for the expanded risk

#### Scenario: The checkpoint exceeds the storage budget

- **WHEN** the proposed checkpoint exceeds available authorized capacity
- **THEN** evaluate a smaller reliable checkpoint or an authorized alternative destination
- **AND** if neither provides adequate protection, pause the risky step, explain the shortfall and continue independent work without deleting data or exceeding the budget

#### Scenario: Another contributor edits the file after the checkpoint

- **WHEN** an authorized rollback would overwrite changes made after the agent's edit
- **THEN** reverse only the agent's changes where separable and verify the resulting state
- **AND** surface any unresolved conflict before overwriting another contributor's work

### Requirement: Choose and verify a proportionate recovery

Jait SHALL compare failure severity, affected users and resources, delay, repair feasibility and cost against rollback risks. It SHALL repair when reasonable, automatically revert its own safe isolated changes when necessary within authority, and obtain informed approval for consequential recovery. It SHALL verify affected workflows and report remaining work.

#### Scenario: A local regression has a clear fix

- **WHEN** a focused test identifies a small correctable error in Jait's change and a repair is low risk
- **THEN** repair the error and rerun the failing and related checks before declaring recovery

#### Scenario: An isolated change keeps breaking working features

- **WHEN** further repair attempts are unlikely to help at reasonable cost and Jait can safely undo its own local change without disturbing other work
- **THEN** automatically revert that change and verify the previously working features
- **AND** keep the requested feature outstanding and reassess alternative approaches

#### Scenario: A rollback would lose new records

- **WHEN** restoring a database checkpoint would discard records created since deployment
- **THEN** withhold the restore, explain the affected records, urgency and safer alternatives and seek informed approval for consequential recovery
- **AND** continue any safe authorized steps that limit further harm

#### Scenario: The rollback command succeeds but the workflow still fails

- **WHEN** a rollback returns success and the affected workflow still fails verification
- **THEN** report the remaining failure, reassess its cause and avoid repeating the same rollback without new evidence
