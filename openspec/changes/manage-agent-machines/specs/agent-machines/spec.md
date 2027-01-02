## ADDED Requirements

### Requirement: Owner-controlled enrollment
The gateway SHALL list the owner's paired nodes and known SSH accounts without treating discovery as authorization. The owner SHALL be able to enroll, pause, edit and forget a machine for a project.

#### Scenario: Another machine joins
- **WHEN** a node pairs or an SSH account is saved
- **THEN** the owner can select it for setup without a source change and no work starts automatically

#### Scenario: Repeat an approved setup
- **WHEN** an owner starts another machine for the same project from existing tasks and limits
- **THEN** the editable draft starts paused, with a new destination, no password, no restart grant and no one-off command permission
- **AND** choosing a template neither saves the draft nor contacts a machine

#### Scenario: A draft changes destination
- **WHEN** an owner changes the selected connection, SSH identity or project after entering credentials and permissions
- **THEN** the draft clears secret input and saved-login selection, pauses work and resets service recovery, shared checkout and one-off command grants before saving

#### Scenario: Revocation or reassignment
- **WHEN** a grant, project, credential, connection or policy changes before dispatch
- **THEN** stale authority cannot start work or redirect it to another endpoint

### Requirement: Private administrative access
Jait SHALL restrict saved passwords to their owner, endpoint and purpose. Administrative credentials SHALL be used only by fixed, authorized maintenance operations.

#### Scenario: Authentication and administration
- **WHEN** an enrolled machine needs SSH login or a privileged restart
- **THEN** the gateway uses the appropriate encrypted credential privately, verifies destination identity and exposes no secret to the model, logs or command arguments

#### Scenario: Gateway changes during enrollment
- **WHEN** a gateway setting changes with the editor open or an owner tries to submit a password over remote HTTP
- **THEN** the browser refuses the submission, clears the password fields and sends no enrollment or password to that destination

#### Scenario: Missing trust
- **WHEN** host identity cannot be verified or a node lacks safe admin support
- **THEN** Jait refuses the operation without trying another password, terminal or machine

### Requirement: Capacity-aware work
Jait SHALL choose a healthy permitted worker for named tasks and reserve its capacity atomically. Free-form commands SHALL require individual review.

#### Scenario: Capacity pressure
- **WHEN** a machine has insufficient unreserved resources, a missing dependency or a full queue
- **THEN** automatic placement can select another eligible machine while an explicitly selected target fails closed

#### Scenario: Owner or project mismatch
- **WHEN** another account, project or restricted execution context requests work
- **THEN** no machine grant or private output is available through that request

#### Scenario: Agent tool discovery
- **WHEN** a gateway project agent asks to run approved work on available machines
- **THEN** discovery offers the enrolled machine tools separately from passive network observations
- **AND** inferred sessions, paired provider sessions and restricted project checks cannot acquire those tools through a nested call or a handoff

#### Scenario: Uncertain completion
- **WHEN** a worker connection or gateway fails during execution
- **THEN** Jait records an interrupted outcome, protects outstanding capacity and never blindly replays the operation

### Requirement: Owned job resources
Jait SHALL bound runtime and output, support isolated job directories and optional private virtual displays, and clean up resources that belong to a job.

#### Scenario: Completion and cancellation
- **WHEN** a job finishes, times out or is cancelled
- **THEN** the worker stops its processes, preserves designated results and reclaims only its disposable data, with recovery for abandoned jobs

#### Scenario: The job stops during setup
- **WHEN** cancellation is already requested or the disk budget is exhausted between checkout preparation and a new process
- **THEN** the worker stops without launching that process and reports the reason

#### Scenario: Observe virtual display
- **WHEN** the owner watches a running private desktop job
- **THEN** Jait returns only that job's virtual display and refuses access to other users and physical screens

### Requirement: Health and recovery controls
Jait SHALL expose status and recent outcomes, recheck enrolled machines with bounded concurrency, and limit automated service recovery to explicit grants.

#### Scenario: Failed service
- **WHEN** an opted-in unit fails on an enrolled machine
- **THEN** at most a bounded number of restarts are attempted with a cooldown, verification and a visible outcome

#### Scenario: Several projects share one protected service
- **WHEN** a second project enrolls the same worker and unit, or a policy is edited, paused or reloaded
- **THEN** the two-attempt limit and ten-minute cooldown still apply to that service across all the owner's mappings
- **AND** an active health sample more than an hour after the last automatic attempt resets that allowance

#### Scenario: Multiple checkouts on the same worker
- **WHEN** more than one project on a worker is due for a health check
- **THEN** the gateway checks one mapping per pass and leaves the other mappings due for subsequent passes, while unrelated workers may run in parallel

#### Scenario: Owner intervention
- **WHEN** automatic checks detect a blocked credential, three consecutive health failures or a second unsuccessful automatic service restart
- **THEN** connected clients of the owner receive a warning without machine identifiers, commands, credentials or raw error text
- **AND** subsequent checks in the same failure state do not repeat it

#### Scenario: Paused or unsupported worker
- **WHEN** the owner pauses management or a prerequisite is unavailable
- **THEN** no new workload is admitted and the interface explains the state
