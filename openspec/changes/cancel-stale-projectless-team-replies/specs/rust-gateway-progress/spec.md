## ADDED Requirements

### Requirement: Cancel a superseded projectless team request

The Rust gateway SHALL cancel an active projectless team completion when the saved assignment or handoff authority no longer matches its claim. The worker SHALL recheck the claim within the existing persistence transaction before saving a reply.

#### Scenario: An owner updates the persona during a reply

- **GIVEN** a projectless team provider request is in flight for a saved persona
- **WHEN** the owner changes that persona while the provider is still waiting
- **THEN** the gateway cancels the provider request and saves no assistant reply for the old persona

#### Scenario: The saved claim remains current

- **GIVEN** the assignment and its handoff authority remain current during a projectless request
- **WHEN** the provider returns a valid reply
- **THEN** the gateway saves the reply through the existing transaction and completes delivery
