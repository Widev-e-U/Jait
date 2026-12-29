## ADDED Requirements

### Requirement: One visible gateway startup sweep
The gateway SHALL run a single immediate sweep, keep per-agent checks exclusive and distinguish startup outcomes from periodic checks.

#### Scenario: An agent has no actionable work
- **WHEN** an enabled agent decides to stay idle at startup
- **THEN** the owner can inspect that decision and its time without a new thread

#### Scenario: Work is already reserved
- **WHEN** a startup check overlaps another check for that profile
- **THEN** it records the overlap without a second execution and other profiles can proceed

### Requirement: Reassess a confirmed project interruption
The gateway SHALL promptly reassess interrupted local project checks on currently assigned work, subject to normal ownership and safety checks.

#### Scenario: The gateway interrupts a project check
- **WHEN** the current assigned check has a verified gateway restart and a later routine review
- **THEN** a fresh decision can run without waiting for the interrupted check's cooldown and the same interruption cannot be consumed twice

#### Scenario: Recovery does not override an existing limit
- **WHEN** a check completed normally, the user stopped work, an agent is busy or paused, or a more recent event or explicit wait exists
- **THEN** the existing restriction or event stays in effect

### Requirement: Owner-only self-check diagnostics
Individual read-only profile inspection SHALL return the same bounded self-check history as the Runs panel.

#### Scenario: Profile inspection
- **WHEN** the owner inspects one profile
- **THEN** the ten most recent outcomes at most are available, without private decision inputs or changes to saved settings

#### Scenario: A future review defers a check
- **WHEN** a gateway check finds a future project review
- **THEN** the owner can see when the review is due in local time and older results without a due time still render

#### Scenario: Another owner inspects the profile
- **WHEN** the profile belongs to someone else
- **THEN** no profile or check history is returned
