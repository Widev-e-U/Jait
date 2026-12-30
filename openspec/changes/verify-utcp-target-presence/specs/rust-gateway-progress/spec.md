## ADDED Requirements

### Requirement: Preserve the approved manual operation
Staged admission SHALL reject changes in target presence or uniqueness under the commit lock even when every matching row belongs to the caller.

#### Scenario: Target changes during the lock wait
- **WHEN** an identical target appears, an existing target disappears or an owned target becomes duplicated after one-time approval
- **THEN** validation rejects the candidate and leaves the stored document untouched

#### Scenario: The approved state remains valid
- **WHEN** an absent target stays absent or a single owned target stays unchanged
- **THEN** the staged candidate remains eligible without writing the document
