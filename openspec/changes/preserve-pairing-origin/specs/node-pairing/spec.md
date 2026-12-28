## ADDED Requirements
### Requirement: Pairing request origin
The web client SHALL preserve the browser origin on same-origin pairing decisions without including the approval path or query in the referrer.

#### Scenario: Approve a pending request
- **WHEN** an owner approves a pending node
- **THEN** the POST carries the page origin and its referrer excludes the pairing link and request ID
