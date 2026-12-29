## ADDED Requirements

### Requirement: Staged update file scope

On Linux the gateway SHALL inspect staged package metadata, installed dependency metadata, and required runtime entries as regular files within the candidate directory.

#### Scenario: An ordinary staged package passes inspection

- **WHEN** a candidate contains valid manifests and all required runtime entries as regular files
- **THEN** the gateway returns the staged version for activation planning

#### Scenario: A staged path reaches a linked file

- **WHEN** a required runtime entry or dependency manifest would be resolved through a link
- **THEN** inspection rejects the candidate before activation planning
