## ADDED Requirements

### Requirement: Compact proxy authorization is confidential in UTCP audit inputs

The native registry SHALL redact compact proxy authorization field values from audit inputs without altering the input passed to the executor.

#### Scenario: An audited UTCP input contains nested credential fields

- **WHEN** a UTCP tool receives nested input with compact proxy authorization fields and an unrelated identifier
- **THEN** the audit copy replaces the credential values with the redaction marker and retains the identifier
- **AND** the executor receives the original input
