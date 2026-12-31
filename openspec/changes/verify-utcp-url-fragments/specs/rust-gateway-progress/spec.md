## ADDED Requirements

### Requirement: Validate remote manual URLs before computing a review digest

The gateway SHALL reject a remote plain tool descriptor containing a URL fragment before producing a review digest.

#### Scenario: A fragment contains a synthetic access token

- **WHEN** a remote manual supplies a plain HTTPS tool URL ending in a fragment containing a synthetic access token
- **THEN** descriptor validation fails and no review digest is produced

#### Scenario: Ordinary HTTPS and prohibited targets

- **WHEN** an isolated manual supplies a public HTTPS tool URL without credentials or a fragment
- **THEN** descriptor validation succeeds and produces a digest
- **AND** replacing that URL with public HTTP, a private address, disallowed loopback, an API key query or an API key variable fails validation and yields no digest
