## ADDED Requirements
### Requirement: Private Messenger recovery guidance
The Messenger skill SHALL distinguish consent from hidden password entry and verify recovery in stages.

#### Scenario: Hidden input unavailable
- **WHEN** a private prompt fails or is cancelled
- **THEN** the guidance stops the operation without asking for the password in chat

#### Scenario: Connection times out
- **WHEN** Matrix accepts the login but the connection response is uncertain
- **THEN** the guidance checks the saved device and sync before reporting success or retrying
