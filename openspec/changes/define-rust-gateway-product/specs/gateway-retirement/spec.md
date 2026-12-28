## ADDED Requirements

### Requirement: Account for the entire reference gateway

Jait SHALL inventory TypeScript capabilities across user journeys, clients, tools, providers, integrations, background work, stored state and operational interfaces. Each capability SHALL have a stable identifier, reference evidence, affected users, a reviewed disposition and rationale. Unclassified or newly discovered reference behavior SHALL block retirement until resolved.

#### Scenario: An interface is missing from Rust

- **WHEN** a TypeScript workflow has no Rust counterpart and no approved retirement
- **THEN** keep the workflow open and identify its missing behavior

#### Scenario: An intentional retirement affects saved data

- **WHEN** a capability is proposed for removal
- **THEN** require explicit product approval, a documented user transition and a disposition for existing data before closing it

#### Scenario: A future feature has no reference dependency

- **WHEN** a planned capability has no TypeScript equivalent and no retained workflow depends on it
- **THEN** track it separately without counting it as a migration failure

### Requirement: Prove each retained or redesigned workflow

Every retained or redesigned capability SHALL link to a normative specification, Rust implementation, automated tests and passing end-to-end results for the candidate. Evidence SHALL identify the revision, environment, client and observed outcome. Intentional behavior changes SHALL document and test the approved replacement and client transition.

#### Scenario: A mapped test was never run

- **WHEN** an inventory entry has a test reference but the candidate has no passing result
- **THEN** report missing verification and withhold retirement

#### Scenario: A redesigned workflow changes a client contract

- **WHEN** Rust changes an event or payload relied on by a supported client
- **THEN** verify compatibility or the approved transition through the affected client, including error handling and reconnect where applicable

### Requirement: Demonstrate operational readiness

Before retirement Jait SHALL demonstrate migration, recovery, performance and reliability against approved workloads and thresholds. Missing criteria, stale evidence and failed checks SHALL keep the gate open.

#### Scenario: Migration and rollback rehearsal

- **WHEN** a representative isolated TypeScript data copy is migrated, interrupted, resumed and rolled back
- **THEN** verify records, permissions, deletions and pending jobs against expected outcomes, including the treatment of writes made after cutover
- **AND** reject recovery that loses acknowledged work or repeats an external action

#### Scenario: Functional parity hides a regression

- **WHEN** workflows pass but latency, resource use, failure rate or recovery time exceeds an approved limit
- **THEN** record the failing measure and keep TypeScript available pending correction and revalidation

### Requirement: Control the transition to Rust and retire the fallback

Jait SHALL distinguish readiness to switch from readiness to retire TypeScript. It SHALL require passing parity checks and successful migration and rollback rehearsals before cutover, maintain one active writer and scheduler, and retain a tested fallback during monitored Rust operation. Permanent retirement SHALL require verified stability under representative real usage and owner approval.

#### Scenario: The outgoing gateway cannot stop

- **WHEN** a switch is requested but the original gateway may still write data or dispatch work
- **THEN** block activation of the replacement until exclusive ownership is verified

#### Scenario: Rust fails after accepting writes

- **WHEN** the approved recovery criteria are triggered after Rust has accepted new work
- **THEN** pause retirement and reconcile committed writes, pending jobs and uncertain actions before activating a compatible fallback
- **AND** if safe recovery cannot be established, stop the transition and report the blocker without overwriting newer work

#### Scenario: A quiet observation period ends

- **WHEN** the agreed time has elapsed but required workflows have not run or monitoring evidence is incomplete
- **THEN** retain the fallback and identify the missing evidence

#### Scenario: A regression interrupts observation

- **WHEN** a monitored workflow exceeds an agreed reliability or performance limit
- **THEN** keep retirement blocked until corrective work and renewed observation demonstrate stability for the affected behavior

#### Scenario: Permanent retirement is approved

- **WHEN** the candidate meets the approved live stability criteria and the owner confirms retirement
- **THEN** remove TypeScript from supported startup, deployment and recovery paths
- **AND** verify clean startup, upgrade and recovery using Rust alone and retain the evidence

### Requirement: Demonstrate stability through real work

The retirement review SHALL combine sustained representative use of Rust, automated regression results, comparable performance measurements, verified recovery and explicit owner approval. It SHALL distinguish operational reliance on TypeScript from deliberate reference tests.

#### Scenario: An everyday workflow still requires TypeScript

- **WHEN** the owner has to return to TypeScript to finish a real task during observation
- **THEN** record the affected workflow and impact, retain the fallback and require a verified Rust fix and renewed observation of that workflow

#### Scenario: A reference run uses TypeScript

- **WHEN** an isolated comparison runs the TypeScript test suite while the owner completes normal work entirely in Rust
- **THEN** count the comparison as test evidence without treating it as an operational fallback

#### Scenario: The target date arrives

- **WHEN** the planned review date arrives
- **THEN** present the candidate revision, observed workflows, incidents, regression results, performance comparison, recovery results and outstanding gaps
- **AND** keep retirement pending if any required evidence or explicit owner approval is missing

### Requirement: Maintain readiness during the Rust trial

Jait SHALL automatically detect and investigate issues from authorized runtime evidence, user reports and test results. It SHALL repair within authority, verify the affected workflow and regressions, maintain a revision-specific readiness report and proactively notify the owner of significant blockers.

#### Scenario: An everyday workflow requires fallback

- **WHEN** a failure forces the owner to finish real work on TypeScript
- **THEN** record the affected build, impact and workaround, alert the owner and investigate the cause
- **AND** keep the issue open until the workflow is verified on Rust

#### Scenario: A repair is within existing authority

- **WHEN** an isolated Rust regression is reproduced and a safe fix is authorized
- **THEN** apply the fix, repeat the failing workflow and related checks and link the results to the tested revision
- **AND** report any remaining failure without claiming recovery

#### Scenario: A fix requires consequential action

- **WHEN** remediation requires an unapproved deployment or destructive data change
- **THEN** preserve evidence, explain the impact and request the required decision while independent checks continue

#### Scenario: Evidence becomes stale

- **WHEN** the candidate changes or a required signal stops arriving
- **THEN** flag affected results for revalidation and distinguish missing evidence from successful operation

### Requirement: Adapt stabilization to workload and evidence

During the trial Jait SHALL combine lightweight continuous diagnostics, event-driven investigation and scheduled regression checks. It SHALL preserve the user's interactive capacity, avoid duplicate work and apply and verify authorized repairs. It SHALL track deferred checks separately from successful checks.

#### Scenario: An ordinary chat fails without a bug report

- **WHEN** authorized diagnostics indicate repeated failures of the same chat operation on one build
- **THEN** open one investigation using the minimum relevant diagnostic evidence and run a focused reproduction
- **AND** report significant user impact promptly without waiting for the scheduled check

#### Scenario: Regression checks compete with active work

- **WHEN** a scheduled suite would consume protected capacity during an interactive task
- **THEN** defer expensive checks, retain the pending work and run only checks that fit the available budget
- **AND** reassess when capacity returns and verify the current revision without duplicating an equivalent active run

#### Scenario: A scheduled check finds a silent regression

- **WHEN** a regression check fails on a workflow that received no recent traffic
- **THEN** investigate the failing case, apply an authorized repair and rerun the case and relevant neighboring checks
- **AND** update the readiness report with the tested build and any unresolved gaps

#### Scenario: Diagnostics stop arriving

- **WHEN** the monitor cannot establish whether a required signal is still available
- **THEN** mark that evidence unavailable, investigate the monitoring gap and withhold a clean stability verdict
