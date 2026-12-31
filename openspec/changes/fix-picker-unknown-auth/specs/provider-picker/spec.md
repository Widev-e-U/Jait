## ADDED Requirements
### Requirement: Login visibility
The chat provider picker SHALL offer login only when the provider supports login, loading has finished and authentication is explicitly false.

#### Scenario: Unknown status after refresh
- **WHEN** a refresh finishes with null or missing authentication
- **THEN** the picker hides login for that account

#### Scenario: Signed-out account
- **WHEN** a login-capable provider confirms sign-out and loading finishes
- **THEN** the picker offers login for that account
