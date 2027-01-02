## ADDED Requirements

### Requirement: Plan-run reads forbid storage

The gateway SHALL prevent storage of GET and HEAD replies for run lists, details, task attempts, integration state and the authenticated plan template list. It SHALL preserve access decisions, response bodies, explicit policies and existing mutation behavior.

#### Scenario: An owner reads an inert saved run

- **WHEN** the owner requests the list, detail, task attempts or local integration state
- **THEN** GET returns the saved data and HEAD returns no body with the same status
- **AND** both replies forbid storage without changing the saved run or starting work

#### Scenario: Another reader asks for saved data

- **WHEN** another account requests the run list or a specific saved run resource
- **THEN** the account sees its own empty list or the usual missing-run response
- **AND** a signed-out reader receives the login error and neither response can be stored

#### Scenario: The template catalog requires authentication

- **WHEN** either account or a signed-out reader requests the template list
- **THEN** both authenticated users receive the existing catalog and signed-out access fails
- **AND** GET and HEAD forbid storage while the read policy leaves POST responses unchanged

#### Scenario: An isolated read inspects its own disposable checkout

- **WHEN** the runner selects the exact plan-run privacy case
- **THEN** it SHALL mount only the verified Git copy read-only with no external network
- **AND** it SHALL reject a changed copy and omit Git for unlisted suite or test names
