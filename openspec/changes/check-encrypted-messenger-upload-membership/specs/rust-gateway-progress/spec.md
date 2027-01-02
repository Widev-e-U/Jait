## ADDED Requirements

### Requirement: Check encrypted attachment membership before upload

The gateway SHALL require current room membership for the sending Matrix account before uploading encrypted media. It SHALL not reuse the pre-upload member list for key sharing.

#### Scenario: Room access cannot be confirmed

- **GIVEN** a locally joined encrypted room
- **WHEN** the server denies a membership read, returns invalid data or omits the sender
- **THEN** the gateway rejects the attachment without uploading media, querying devices, sharing a key or sending a room message
- **AND** a replaced local connection or lost room access during that read prevents upload

#### Scenario: Membership changes during upload

- **WHEN** the server confirms the sender before upload and omits the sender from the fresh member list after upload
- **THEN** the gateway stops before device lookup, key sharing or room delivery

#### Scenario: The room remains accessible

- **WHEN** the current owner sends a permitted attachment
- **THEN** encrypted media remains encrypted and only the fresh member list governs key sharing
- **AND** a plain room retains its existing body, metadata and upload behavior
