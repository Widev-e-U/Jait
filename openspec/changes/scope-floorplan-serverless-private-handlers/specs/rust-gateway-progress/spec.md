## ADDED Requirements

### Requirement: Scope directly attributed Serverless routes to verified exports

Managed Rust Floorplan builds and source-backed refreshes SHALL omit a directly attributed Serverless route only when matching scoped source proves its named local function is private to the module.

#### Scenario: An HTTP config names a private function

- **WHEN** a Serverless HTTP event names a local function that the supported source module does not export
- **THEN** the gateway omits the uniquely matched route and its inferred graph links

#### Scenario: An export or attribution is ambiguous

- **WHEN** the function is exported, wrapped, re-exported, dynamically attributed or from a different source snapshot
- **THEN** the gateway preserves the existing route and canonical inputs

### Requirement: Resolve bundled Floorplan fixtures inside offline binary checks

The offline matrix runner SHALL supply the same verified read-only skill fixture to tests using a compile-time checkout-relative lookup and tests using the explicit environment override.

#### Scenario: An exact offline case reads the real bundled assets

- **WHEN** a frozen Floorplan binary case opens the bundled skill at the repository-relative path
- **THEN** it reads the checked fixture inside the network-disabled container
- **AND** an explicit fixture override resolves to the same copy
- **AND** the isolated gateway launches the runner's Node executable with a cleared environment
