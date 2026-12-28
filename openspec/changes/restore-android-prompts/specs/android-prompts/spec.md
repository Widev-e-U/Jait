## ADDED Requirements

### Requirement: Android prompt delivery
The phone SHALL present questions and approvals on the UI thread when active with overlay permission, preserving explicit consent.

#### Scenario: An unlocked phone receives a request
- **WHEN** a background message delivers a question or approval with overlay permission
- **THEN** the phone shows the matching prompt and removes it when cleared

#### Scenario: Locked phone
- **WHEN** a request arrives while locked
- **THEN** only the notification is posted

#### Scenario: Approval dismissal
- **WHEN** an approval overlay is dismissed without choosing an action
- **THEN** no decision is sent and the notification remains available
