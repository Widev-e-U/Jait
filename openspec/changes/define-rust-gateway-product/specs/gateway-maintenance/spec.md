## ADDED Requirements

### Requirement: Deploy only authorized and reversible gateway fixes

Jait SHALL automatically deploy an authorized, verified and reversible fix at a safe opportunity. It SHALL recheck deployment authority, candidate identity, test evidence, rollback compatibility and active work before switching. It SHALL ask before consequential changes or when uncertain.

#### Scenario: An authorized routine fix is ready

- **WHEN** the tested build matches the candidate, the installation permits automatic deployment and current work can safely resume on either version
- **THEN** deploy without a redundant approval prompt and retain the prior verified release for recovery

#### Scenario: The tested candidate changes

- **WHEN** the build scheduled for activation differs from the verified build
- **THEN** withhold activation until the replacement passes the required checks

#### Scenario: A consequential migration accompanies the fix

- **WHEN** an update would make stored data incompatible with the previous release
- **THEN** explain the impact and recovery options and require informed approval and a verified recovery path before proceeding

### Requirement: Preserve work across restart

Jait SHALL keep active conversations, queued tasks, approvals and scheduled work recoverable within applicable privacy limits. It SHALL prevent concurrent writers or schedulers and reconcile in-flight operations before resuming them.

#### Scenario: A restart would interrupt work that cannot be restored

- **WHEN** an active session cannot be checkpointed within its retention rules or a running operation cannot safely pause
- **THEN** defer the routine restart and reassess when the blocking activity finishes

#### Scenario: A worker reconnects after restart

- **WHEN** a queued task, a pending approval and a dispatched action with unknown outcome exist at restart
- **THEN** restore their current ownership and status, keep the approval pending and reconcile the action before any retry
- **AND** resume eligible work once without repeating completed effects

### Requirement: Verify the running release and recover from failure

Jait SHALL verify the running build, readiness, storage access, session recovery, scheduler ownership and affected functionality after restart. An independent recovery path SHALL restore the last verified compatible release on failure when safe and authorized, verify recovery and report the outcome.

#### Scenario: The process starts but the affected workflow fails

- **WHEN** the health endpoint responds but a representative check of the repaired workflow fails
- **THEN** stop the failed release, safely restore the compatible previous version and repeat the health and workflow checks
- **AND** report the failed update separately from the recovery result and prevent an automatic retry loop

#### Scenario: Safe rollback cannot be established

- **WHEN** switching back could discard newer writes or ownership of running tasks is uncertain
- **THEN** prevent conflicting execution, preserve the current data and alert the owner through the available recovery path without claiming success

### Requirement: Coordinate compatible updates across devices

Jait SHALL automatically manage authorized gateway and client updates subject to device preferences, platform restrictions and existing approval rules. It SHALL check compatibility before rollout, preserve supported workflows across mixed versions and track each device independently.

#### Scenario: An older phone reconnects after a gateway update

- **WHEN** a supported phone was offline during rollout and reconnects on its previous version
- **THEN** preserve compatible chat and approval workflows, recheck update eligibility and keep unsupported features disabled
- **AND** avoid reporting the phone as updated until verified

#### Scenario: A paired watch depends on a newer phone client

- **WHEN** activating a watch feature requires a phone capability that is still unavailable
- **THEN** defer activation until the phone and watch can work together and retain existing compatible behavior

#### Scenario: A device requires a local decision

- **WHEN** Android requires installation permission or the user has selected manual installation
- **THEN** present the required action, respect refusal and mark the update pending or declined without bypassing the restriction

### Requirement: Verify and recover each client update

Jait SHALL verify the running version and a representative gateway interaction after installation. On failure it SHALL restore a verified compatible release when safe and authorized, verify recovery and report unresolved devices individually. It SHALL respect platform limits on downgrades.

#### Scenario: A desktop update installs but cannot reconnect

- **WHEN** the desktop reports the expected version but fails its gateway connection check
- **THEN** mark verification failed, restore the previous compatible version when permitted and verify connectivity again
- **AND** keep working devices available and report the desktop outcome separately

#### Scenario: A watch cannot install an older release

- **WHEN** the watch platform rejects a downgrade after a failed update
- **THEN** stop downgrade attempts, preserve available compatible functions and offer a supported corrective update or recovery instructions
- **AND** leave the watch unresolved until its running version and interaction are verified
