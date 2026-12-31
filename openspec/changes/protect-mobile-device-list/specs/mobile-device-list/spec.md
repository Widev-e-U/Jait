## ADDED Requirements

### Requirement: Private mobile device lists
The Rust gateway SHALL send `Cache-Control: private, no-store` on GET and HEAD for /api/mobile/devices while preserving authentication and registry behavior.

#### Scenario: Before and after registration
- **WHEN** a signed-in client requests the list before and after registering a phone
- **THEN** GET returns 200 with an empty list first and the registered device afterward
- **AND** HEAD returns 200 without a body and both methods carry the private no-store policy

#### Scenario: Anonymous request
- **WHEN** an anonymous client requests the list
- **THEN** GET and HEAD return 401 with the same cache policy and HEAD has no body
