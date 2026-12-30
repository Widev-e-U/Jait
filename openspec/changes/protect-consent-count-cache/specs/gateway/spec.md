## ADDED Requirements

### Requirement: Keep pending consent counts private
The gateway SHALL send Cache-Control private, no-store on successful GET /api/consent/count responses and count only visible requests.

#### Scenario: An owner has a pending request
- **WHEN** the owner and an unrelated account fetch their counts
- **THEN** the owner sees one and the other account sees zero with both responses marked private, no-store

#### Scenario: The owner resolves the request
- **WHEN** both accounts fetch their counts again
- **THEN** both receive zero and the same cache protection
