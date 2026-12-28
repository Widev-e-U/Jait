## ADDED Requirements

### Requirement: Trace concise progress to live work

Jait SHALL default to concise progress updates and let authorized users follow each update into the corresponding Chat or Thread without searching manually. It SHALL preserve access to live conversations, assignments, dependencies, decisions, tool activity and outcomes at the depth available in existing Chats and Threads.

#### Scenario: An agent reports a blocker

- **WHEN** a coordinator reports that testing is waiting for a build
- **THEN** let the user follow the dependency to the responsible agent, assignment, live build activity and originating messages
- **AND** allow a return to the coordinator's update without losing the user's place

#### Scenario: An agent revises a decision

- **WHEN** a reviewer challenges an implementation and an agent changes course
- **THEN** show the authorized exchange, decision, recorded justification and affected tasks in order

#### Scenario: A tool fails and is retried

- **WHEN** the user inspects a successful test run after an earlier failure
- **THEN** show each attempt separately with its agent, timing, permitted inputs, output or error and result
- **AND** allow inspection of the original failure even after the progress summary reports success

### Requirement: Preserve accurate history and cost visibility

Jait SHALL reconcile live and retained execution history across reconnects and completion. It SHALL attribute usage and cost to contributing work where available, distinguish measured amounts from estimates and identify missing detail. Access, redaction and retention rules SHALL apply to summaries and detail views alike.

#### Scenario: The user reconnects during execution

- **WHEN** the user reconnects after an agent finishes one tool call and starts another
- **THEN** reconcile events without duplicating attempts and distinguish completed work from activity still running
- **AND** keep retained details reachable after the task finishes

#### Scenario: Several Threads contribute to one outcome

- **WHEN** the user expands a task's cost summary
- **THEN** show available usage and cost by agent and Thread without counting child usage twice
- **AND** label estimates and unknown costs explicitly

#### Scenario: A detail is unavailable

- **WHEN** a tool result is truncated or no longer retained
- **THEN** indicate the limitation and offer the authorized original when available without rerunning the action

#### Scenario: A user can see a shared task but not a private contribution

- **WHEN** a user opens a shared update that depends on a restricted conversation
- **THEN** show only permitted status and prevent disclosure of protected content through previews, direct links or tool details

### Requirement: Synchronize direct intervention at every authorized level

Jait SHALL let users steer, pause, stop, redirect and reassign delegated work directly within their authority. It SHALL automatically inform affected coordinators, update dependencies and reconcile conflicting instructions before affected work proceeds. It SHALL show pending, applied or blocked status and respect disclosure limits.

#### Scenario: A user redirects a nested assignment

- **WHEN** the user tells a frontend specialist to keep the current layout despite a coordinator's earlier redesign plan
- **THEN** apply the correction to the specialist's assignment, inform affected coordinators and update the dependent visual checks
- **AND** keep unrelated backend work running without requiring the user to repeat the correction

#### Scenario: A paused task supplies a dependency

- **WHEN** the user pauses an agent preparing an interface that another task needs
- **THEN** mark the dependent step as waiting and prevent the coordinator from automatically restarting the paused task
- **AND** recheck the dependency before resuming the affected step

#### Scenario: A stopped worker returns late

- **WHEN** a result arrives after the user stops the originating assignment
- **THEN** prevent the late result from advancing the cancelled plan and report any effects already committed

#### Scenario: A user reassigns unfinished work

- **WHEN** the user transfers a task to another authorized agent
- **THEN** reconcile work in flight, prevent duplicate execution and pass only permitted progress and task-specific authority to the new agent
- **AND** update the coordinator's assignment record while retaining original responsibility for the final outcome

#### Scenario: Two user instructions conflict

- **WHEN** permitted evidence cannot establish whether a new direction replaces an earlier user requirement
- **THEN** pause the conflicting step, explain the conflict and ask the user for the smallest necessary decision
- **AND** prevent older queued instructions from silently overriding the answer

#### Scenario: A viewer lacks control permission

- **WHEN** a user can inspect a Thread but lacks authority to redirect it
- **THEN** reject the intervention without changing the assignment or its dependencies

### Requirement: Resolve disagreements through independent assessment and evidence

Jait SHALL encourage independent assessments, examine disputed assumptions and compare alternatives using consistent criteria. It SHALL test alternatives when authorized and worth the cost. The responsible agent SHALL escalate consequential or unresolved disagreements to the user before committing to the disputed action.

#### Scenario: A reviewer challenges the majority

- **WHEN** a reviewer reproduces a failure that the coordinator and two contributors believed was fixed
- **THEN** check the reproduction against the current version and reopen the affected work if confirmed
- **AND** keep the contrary evidence visible in the authorized decision history

#### Scenario: A small test can resolve a routine choice

- **WHEN** two agents disagree about which local change meets an agreed performance target and a low-cost comparison is authorized
- **THEN** test both under the same conditions and use the evidence to select a qualifying option within scope
- **AND** record the reason without requiring unanimous agreement

#### Scenario: Further debate would not resolve the trade-off

- **WHEN** the available evidence cannot settle a disagreement and further tests would exceed the available budget
- **THEN** stop the debate and ask the user a focused question with the options, evidence, uncertainty and recommendation
- **AND** continue unrelated authorized work while the disputed step waits

#### Scenario: A consequential disagreement has a leading option

- **WHEN** agents disagree about replacing a production database and a trial favors replacement but the change risks irreversible data loss
- **THEN** explain the trial result, strongest objection, recovery options and consequences to the user
- **AND** withhold the disputed change pending the required informed decision
