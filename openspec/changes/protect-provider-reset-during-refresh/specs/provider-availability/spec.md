## ADDED Requirements

### Requirement: Refresh gateway availability after an explicit model reset

The gateway SHALL prevent an availability round that was still running at model reset from populating the cache or fulfilling post-reset reads with its superseded rows.

#### Scenario: Reset during background refresh
- **WHEN** a stale read starts a delayed refresh, the registry changes and a gateway reset occurs before publication
- **THEN** normal and forced reads after reset return the replacement rows and subsequent cached reads reuse them

#### Scenario: Multiple resets in one round
- **WHEN** repeated gateway resets occur while one availability round is blocked
- **THEN** only one replacement round starts after the blocked round finishes and concurrent readers share it

#### Scenario: Ordinary invalidation
- **WHEN** the generic cache is invalidated during a cold probe without a gateway reset
- **THEN** readers continue to share that probe without starting a replacement round
