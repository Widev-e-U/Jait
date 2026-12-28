## ADDED Requirements
### Requirement: Offline add consent
The Rust comparison SHALL stage a plain manual only for an interactive owner with matching explicit consent and stable stored ownership.
#### Scenario: Another owner takes the target
- **WHEN** the saved owner changes during approval
- **THEN** staging fails without a write or discovery
#### Scenario: Stable add
- **WHEN** the owner explicitly approves the exact proposal and the target remains absent
- **THEN** staging returns the proposed row without a saved tool approval
#### Scenario: Unrelated decision
- **WHEN** a decision is automatic, denied or belongs to another request or action
- **THEN** staging fails
