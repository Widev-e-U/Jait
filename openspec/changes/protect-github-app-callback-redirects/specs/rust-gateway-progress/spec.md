## ADDED Requirements

### Requirement: Prevent storage of GitHub App callback redirects

The Rust gateway SHALL return Cache-Control: no-store on GitHub App callback redirects while preserving the original 302 status, destination and signed-state checks.

#### Scenario: An invalid state or missing code stops setup

- **WHEN** the callback receives an invalid state or valid state without a code or installation ID
- **THEN** the gateway redirects to the corresponding error with no-store and skips the exchange
- **AND** invalid state reveals no agent identifier

#### Scenario: A valid manifest callback completes

- **WHEN** the owner setup state and a valid code reach the callback
- **THEN** the gateway redirects to the installed result with no-store and the existing agent identifier
- **AND** the installation URL flow still succeeds
