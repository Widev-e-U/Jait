## ADDED Requirements

### Requirement: Preserve saved UTCP API key policy during plain replacement

The gateway SHALL allow a plain replacement candidate only if the target has no applyApiKeyToTools field or its value is boolean false.

#### Scenario: An active or malformed flag exists before consent

- **WHEN** the saved flag is true, null, a number or a string
- **THEN** staging declines before requesting consent and preserves the file

#### Scenario: The flag changes while waiting for the commit lock

- **WHEN** the owner approves once and the stored flag changes before admission
- **THEN** validation rejects the candidate and preserves the current bytes

#### Scenario: A plain target remains unchanged

- **WHEN** the flag stays absent or false and a different manual has an active flag
- **THEN** the eligible owner may obtain a validated candidate after individual consent without writing the file
