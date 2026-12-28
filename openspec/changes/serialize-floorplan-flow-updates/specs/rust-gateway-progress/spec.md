## ADDED Requirements

### Requirement: Serialize Floorplan saved-flow updates

The native gateway SHALL serialize mutations to the custom-flow list for the same resolved project.

#### Scenario: Concurrent updates affect different flow IDs

- **WHEN** authenticated requests concurrently save distinct flows to the same resolved project
- **THEN** a subsequent read includes both flows

#### Scenario: A viewer changes an existing flow

- **WHEN** an authenticated viewer saves a flow with an existing ID or deletes a flow by ID
- **THEN** the gateway returns the full stored list with the requested replacement or deletion applied
