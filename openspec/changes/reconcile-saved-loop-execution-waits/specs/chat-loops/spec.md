## ADDED Requirements

### Requirement: Reconcile an explicit execution wait before automatic goal continuation

The Rust gateway SHALL preserve an explicit saved execution wait across a restart. When the live monitor has no matching execution it SHALL require a conclusive settlement for the same owner, active chat, terminal and execution before automatically reviewing or dispatching the next goal turn.

#### Scenario: An execution has a confirmed outcome after restart

- **WHEN** a running goal waits for a command absent from the live monitor and the matching saved settlement records a completed or failed exit with a finite code or an explicit timeout
- **THEN** the goal may continue through normal authorization with the outcome and reference once, even after eight newer receipts
- **AND** recovery neither resubmits the command nor loads its saved output

#### Scenario: An absent watcher leaves the result unknown

- **WHEN** the settlement is missing, expired, malformed, inconclusive or belongs to a different owner, session, terminal or execution
- **THEN** the affected running goal pauses with an explanation and retains its wait without a review call, provider turn or command retry
- **AND** repeated wakeups leave the pause unchanged and independent goals remain eligible

#### Scenario: The wait changes during review

- **WHEN** the owner stops, pauses or replaces the goal, the session loses authority or the settlement is unavailable at the final read
- **THEN** a stale decision cannot advance the goal or overwrite a newer control

#### Scenario: Live commands and independent work retain their behavior

- **WHEN** the matching command is running or its receipt is still being written
- **THEN** the goal waits for the existing wakeup without polling or pausing
- **AND** a known live result or a goal without an execution wait retains its ordinary continuation checks
