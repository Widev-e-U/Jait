## ADDED Requirements

### Requirement: Keep project membership reads private

The gateway SHALL send Cache-Control private, no-store on GET and HEAD project member responses and use identical read permissions for both methods.

#### Scenario: An owner or current member reads the list

- **WHEN** an owner or current member requests the active project member list
- **THEN** GET returns the existing member records and owner-specific management flag and HEAD returns the same status with an empty body
- **AND** both responses forbid storage

#### Scenario: Access is denied

- **WHEN** an anonymous, unrelated or revoked caller requests the list
- **THEN** the gateway returns 401 for anonymous requests or 404 for inaccessible projects with no member records and no cache storage
- **AND** HEAD returns an empty body
