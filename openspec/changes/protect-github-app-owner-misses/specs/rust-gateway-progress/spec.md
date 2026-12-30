## ADDED Requirements

### Requirement: Owner-specific GitHub App reads

The Rust gateway SHALL prevent storage of successful GitHub App detail reads and authenticated agent lookup misses for detail and intake.

#### Scenario: An owner opens the connection before and after setup

- **WHEN** the owner reads the connection before and after setup
- **THEN** both responses carry Cache-Control: no-store and accurately report webhook secret availability

#### Scenario: A different owner requests the same resources

- **WHEN** a different authenticated owner reads detail or intake
- **THEN** both responses carry Cache-Control: no-store and return 404 with only the agent_not_found detail
