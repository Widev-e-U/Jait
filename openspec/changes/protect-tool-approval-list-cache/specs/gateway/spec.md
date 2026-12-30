## ADDED Requirements

### Requirement: Protect saved tool approval lists
The gateway SHALL send Cache-Control private, no-store on successful GET /api/consent/tool-approvals responses and return only the authenticated user's approvals.

#### Scenario: An owner reads saved approvals
- **WHEN** an owner with two saved approvals requests the list
- **THEN** the response includes both approvals and private, no-store

#### Scenario: Another account has no approvals
- **WHEN** that account requests the list
- **THEN** its approval list is empty and the response includes private, no-store
