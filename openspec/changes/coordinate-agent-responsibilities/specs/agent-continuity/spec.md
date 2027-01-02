## ADDED Requirements

### Requirement: Durable, exclusive reconsideration
The gateway SHALL reconcile enabled agents at startup and dispatch due decisions with bounded concurrency, recovery, and fresh checks of authority.

#### Scenario: Seven future routine decisions
- **WHEN** the gateway starts with seven eligible agents holding future routine project reviews
- **THEN** all seven reassess their current work once and their new deadlines are honored without waiting for a full profile sweep

#### Scenario: An explicit restriction survives a restart
- **WHEN** a follow-up is still in the future, a provider is backing off, work is stopped, or an agent is paused, halted, running or in recovery
- **THEN** the gateway preserves the restriction and avoids duplicate execution

#### Scenario: Two consumers and a crash
- **WHEN** two consumers encounter the same due review or a claim expires after a crash
- **THEN** only the current claimant can commit a decision and any newer signal survives

#### Scenario: A deadline moves forward
- **WHEN** an earlier deadline is committed during a timer wait
- **THEN** the queue recalculates its next deadline and processes a bounded batch including routine reviews

### Requirement: Hierarchical follow-through
The gateway SHALL retain accountable oversight until the current goal has verified completion, while enforcing existing ownership, stop and disclosure rules.

#### Scenario: A specialist is stuck
- **WHEN** a delegated milestone is blocked or idle without a useful wait or live execution
- **THEN** the nearest available manager can examine the problem even with no personal milestone, and unresolved issues can move up the reporting chain without a message loop

#### Scenario: A peer answers or evidence changes
- **WHEN** an authorized peer returns a result for a current question or a relevant dependency changes
- **THEN** the waiting requester or affected owner can reassess using scoped evidence without a duplicate handoff or a new grant

#### Scenario: A prerequisite is verified
- **WHEN** an authorized milestone update changes evidence for a listed prerequisite
- **THEN** its dependent owner can reconsider without a new grant, unrelated agents stay asleep and invalid or cyclic references are rejected

#### Scenario: Stale or completed work
- **WHEN** the user replaces the goal, withdraws an assignment or closes the objective
- **THEN** obsolete decisions cannot start work and the existing completion checks require evidence and independent verification

### Requirement: Selective work and visibility
The gateway SHALL restrict source activity to subscribed agents, bound resource consumption and expose current decision state to the owner.

#### Scenario: A source changes repeatedly
- **WHEN** a subscribed calendar, email, Messenger, memory, job or project source produces duplicate changes
- **THEN** only authorized work is brought forward, stale results are rejected, and unchanged idle agents require no repeated model call

#### Scenario: The user inspects an agent
- **WHEN** the owner opens Runs or inspects a saved profile
- **THEN** they can see the reason and time of the next check and relevant responsibility details without private decision inputs

#### Scenario: Gradual activation
- **WHEN** observation or team-specific activation is selected
- **THEN** observing a decision creates no second execution and rollback preserves existing work
