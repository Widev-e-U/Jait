## ADDED Requirements
### Requirement: Scoped review freshness
The matrix SHALL retain reviewed credit for unrelated function edits and invalidate changed dependencies.
#### Scenario: Another function changes
- **WHEN** only an unrelated body changes
- **THEN** the scoped comparison remains current
#### Scenario: Reviewed code changes
- **WHEN** a required function changes or disappears
- **THEN** the row loses credit and its associated binary case is selected for targeted verification
