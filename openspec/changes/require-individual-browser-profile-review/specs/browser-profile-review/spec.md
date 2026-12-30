## ADDED Requirements

### Requirement: Require an individual review for browser profile tool changes

The Rust gateway SHALL require the owning user's approval of each tool action that changes a saved browser profile or its assignment. Existing Chat autonomy and session-wide approvals SHALL carry the same restriction. The gateway SHALL present the action and affected profile in the review and keep the settings at their previously authorized state until approval.

#### Scenario: An agent proposes a browser-profile change in personal Chat

- **GIVEN** the caller requests a valid change to a saved browser profile or default
- **WHEN** the request comes from personal Chat, including Full Access or a Chat with broad session approval
- **THEN** the gateway presents an individual review for that same change
- **AND** lists the current settings until the owner approves

#### Scenario: The owner rejects or approves the reviewed change

- **WHEN** the owner rejects the pending profile change
- **THEN** the gateway reports the rejection and retains the current settings
- **WHEN** the owner approves a pending change
- **THEN** the gateway applies that confirmed change for the same account

#### Scenario: A caller reads inventory or requests an unsupported operation

- **WHEN** the owner lists browser profiles
- **THEN** return the authorized profile inventory through the existing read path
- **AND** reject requests to use private setup through the tool
- **AND** keep each account's profile data isolated
