## ADDED Requirements

### Requirement: Derive agent diagnostics from live state
Rust profile service reads SHALL ignore persisted checkHistory, activeTasks and liveState fields without changing stored data.

#### Scenario: An old profile contains stale self-checks
- **WHEN** an owner lists or selects a profile with stored runtime fields
- **THEN** raw service results omit those fields and retain the saved task configuration
- **AND** the authenticated HTTP view includes only the ten newest outcomes for that owner and agent
