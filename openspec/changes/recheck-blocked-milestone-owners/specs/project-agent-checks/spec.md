## ADDED Requirements
### Requirement: Owners can check blocked milestones
The gateway SHALL retain blocked milestones for owner review within the assigned project and keep coordinator notifications.

#### Scenario: Dependency changes
- **WHEN** an owned milestone becomes blocked
- **THEN** the owner and coordinator receive review signals and the owner sees the reason and can verify changes under existing permissions

#### Scenario: Scope changes
- **WHEN** a milestone becomes blocked during an active check or an assignment is cancelled
- **THEN** the old tool admission is invalid and cancellation prevents further work
