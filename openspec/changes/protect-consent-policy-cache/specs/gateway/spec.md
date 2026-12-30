## ADDED Requirements

### Requirement: Protect consent policy reads
The gateway SHALL require authentication for GET /api/consent/policy and send Cache-Control private, no-store with a successful response.

#### Scenario: Missing credentials
- **WHEN** a caller requests the policy without credentials
- **THEN** the gateway returns 401 without policy details

#### Scenario: Two authenticated users request the gateway policy
- **WHEN** each user reads the active policy
- **THEN** both receive private, no-store, a tool count matching the permissions and mandatory consent for unknown tools
