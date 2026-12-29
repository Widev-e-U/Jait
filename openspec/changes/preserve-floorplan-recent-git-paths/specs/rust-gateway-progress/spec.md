## ADDED Requirements

### Requirement: Match uncommitted root-checkout changes to exact Floorplan card paths

The Rust gateway SHALL offer a read-only recent-work query for the local checkout at the authorized project root. It SHALL preserve exact project-relative paths when matching uncommitted changes to Floorplan cards.

#### Scenario: An uncommitted path requires Git quoting

- **WHEN** an authorized root checkout has an uncommitted path with Unicode, quotes, or a literal arrow
- **THEN** the query reports the exact path
- **AND** the built graph contributes a card only when the path matches exactly

#### Scenario: An uncommitted rename has two Git paths

- **WHEN** Git records an uncommitted rename
- **THEN** the query uses the destination to find the current card
- **AND** the old path does not appear as another uncommitted change from the rename record

#### Scenario: A checkout cannot be verified within the project

- **WHEN** the project has no verified local root checkout or its Git metadata escapes the authorized root
- **THEN** the query reports that recent-work status is unavailable
- **AND** it does not read a different checkout

#### Scenario: A project already has annotations

- **WHEN** the query reports recent-work status
- **THEN** the existing graph, cached changes and recent-work annotations remain unchanged
