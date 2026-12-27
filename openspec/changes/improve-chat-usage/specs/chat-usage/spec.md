## ADDED Requirements

### Requirement: Reliable history
The web client SHALL use gateway time for rolling windows and preserve the last successful result for a failed refresh of the same selection.

#### Scenario: Rolling window
- **WHEN** a user opens Chat usage or selects a rolling period
- **THEN** the request specifies the period without client start or end timestamps

#### Scenario: Explicit boundaries
- **WHEN** a user applies a custom range or selects all time
- **THEN** the request includes the exact UTC boundaries or the all-time flag respectively

#### Scenario: Interrupted update
- **WHEN** a refresh fails after a bounded retry
- **THEN** matching data stays visible with a retry action and changing the filters hides unrelated data

### Requirement: Accessible token graph
The Chat usage tab SHALL prioritize a responsive interactive graph with compact secondary controls and equivalent numeric data.

#### Scenario: Inspect usage
- **WHEN** history is available at desktop or phone width
- **THEN** users can inspect reported and estimated values by date with a pointer, touch or keyboard and expand the exact counts

#### Scenario: Refine results
- **WHEN** users filter by provider, model or date
- **THEN** the graph updates and they can reset the filters even for empty results
