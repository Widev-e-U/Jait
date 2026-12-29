## ADDED Requirements

### Requirement: Approve an explicit reviewed selection once

The Rust gateway SHALL offer an authenticated operation that resolves explicit, reviewed, one-time consent selections in one authorized session. The gateway SHALL verify eligibility and aggregate effects against current authority before claiming decisions. It SHALL return a result for each requested item without creating standing, profile or session authority.

#### Scenario: An owner submits reviewed compatible requests

- **GIVEN** multiple pending cached connection status checks are eligible in the owner's session
- **WHEN** the owner submits the exact request IDs and reviewed revisions of a subset
- **THEN** resolve the selected eligible requests with one-time consent
- **AND** leave unselected requests pending and synchronize the ordinary pending views

#### Scenario: The selection mixes compatible and separately reviewed effects

- **WHEN** a selection includes eligible checks and a production deployment, external call, private message lookup or a request with unverified prerequisites
- **THEN** identify the known requests that require separate review without approving them
- **AND** proceed with the remaining eligible selection only if the combined effect can be established as safe

#### Scenario: The requested combination exceeds its certified limit

- **WHEN** a submitted combination exceeds the gateway's authorized bound or requires a shared budget the gateway cannot evaluate
- **THEN** withhold approval for the affected combination and explain the constraint without creating any of its consent decisions

#### Scenario: A reviewed request is superseded and a new request arrives

- **WHEN** the owner submits an old revision, a resolved request or a cancelled request while a new prompt is pending
- **THEN** require current review for the unavailable selection
- **AND** leave the new request untouched and reevaluate the other selected requests

#### Scenario: Another owner or a replay submits a selection

- **WHEN** a different user, revoked owner or concurrent duplicate submits the selection
- **THEN** disclose no foreign request metadata and claim each authorized request at most once
- **AND** keep subsequent requests, saved tool approvals, trust and session modes unchanged

#### Scenario: Access changes after the decision

- **WHEN** the operator resolves a selected check and the original tool loses authority before reading
- **THEN** the tool refuses the read using its existing dispatch safeguards
