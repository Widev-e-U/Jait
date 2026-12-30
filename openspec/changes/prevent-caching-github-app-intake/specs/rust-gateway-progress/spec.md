## ADDED Requirements

### Requirement: Private intake reads

The Rust gateway SHALL send Cache-Control: no-store on successful authenticated GitHub App intake reads.

#### Scenario: An owner checks intake before and after a delivery

- **WHEN** an owner reads intake before configuring rules and again after a matching webhook delivery
- **THEN** both responses carry no-store and return the corresponding rules and decisions in observe mode
- **AND** a different owner receives a 404 for that agent
