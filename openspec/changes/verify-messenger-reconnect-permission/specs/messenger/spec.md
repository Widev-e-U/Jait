## ADDED Requirements

### Requirement: Distinguish Messenger sign-out from gateway restart

The gateway SHALL clear assistant access on disconnect and restore an explicit grant only for its saved session.

#### Scenario: An old sync finishes after a replacement login

- **GIVEN** an opted-in owner disconnects during sync and signs in again
- **WHEN** the earlier response arrives
- **THEN** the replacement session remains restricted
- **AND** an unrelated user without a connected account cannot grant access

#### Scenario: The owner opts in again and restarts the gateway

- **GIVEN** the owner grants access in the replacement session
- **WHEN** the gateway restarts with that session before its first new sync completes
- **THEN** that account has its saved grant and its permitted cached messages
- **AND** excluded messages and other users' data remain unavailable
