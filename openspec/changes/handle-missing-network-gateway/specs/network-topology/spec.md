## ADDED Requirements

### Requirement: Render topology without gateway metadata

The Network page SHALL remain usable when the topology API returns a null gateway.

#### Scenario: Available topology without a gateway

- **WHEN** the topology returns a null gateway and includes other nodes
- **THEN** the page shows the available nodes and allows resource inspection
- **AND** the graph omits connections to absent nodes

#### Scenario: Empty topology without a gateway

- **WHEN** the topology returns a null gateway and no nodes
- **THEN** the page shows the existing empty state and keeps refresh available
