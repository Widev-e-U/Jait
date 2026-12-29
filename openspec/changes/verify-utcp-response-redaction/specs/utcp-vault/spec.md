## ADDED Requirements

### Requirement: Verify redacted native UTCP response strings

The native gateway SHALL withhold a vault-backed UTCP response if rewriting any JSON string value leaves the resolved credential in the resulting string.

#### Scenario: Adjacent text forms the credential after redaction

- **WHEN** removing a credential echo joins adjacent characters into the same credential
- **THEN** the gateway withholds the response and returns its existing redaction error

#### Scenario: Ordinary redaction succeeds

- **WHEN** an echoed credential can be replaced without a remaining match
- **THEN** the gateway returns the redacted value and preserves unrelated fields

#### Scenario: A member name contains the credential

- **WHEN** a response member name contains the credential
- **THEN** the gateway withholds the response
