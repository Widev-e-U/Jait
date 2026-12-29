## ADDED Requirements

### Requirement: GitHub App tests use an ephemeral offline signing identity

The binary fixture SHALL generate a fresh 2048-bit RSA identity from the image's existing Node runtime with no external service, static private key, or additional mount.

#### Scenario: The image lacks an openssl command

- **WHEN** the GitHub App test starts
- **THEN** the test SHALL generate a usable PKCS8 PEM in memory and continue to exercise the existing local mock

#### Scenario: The key generator fails

- **WHEN** the generator fails or exits unsuccessfully
- **THEN** setup SHALL fail before starting the gateway without logging the key
