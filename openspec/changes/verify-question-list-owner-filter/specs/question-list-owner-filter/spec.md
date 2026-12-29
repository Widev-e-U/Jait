## ADDED Requirements

### Requirement: Verify public question list ownership

The public question list inventory SHALL map evidence that the composed Rust gateway only returns requests owned by the authenticated caller.

#### Scenario: An authenticated caller lists a mix of pending requests

- **WHEN** the caller requests the pending list with and without a single session filter
- **THEN** the gateway returns the caller's matching request and excludes requests without a stored owner
- **AND** a different authenticated caller does not see those requests
- **AND** the offline reference comparison verifies that TypeScript includes the unowned fixture while Rust excludes it
