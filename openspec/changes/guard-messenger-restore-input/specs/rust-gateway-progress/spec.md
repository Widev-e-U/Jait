## ADDED Requirements

### Requirement: Select one Messenger recovery key before restoring

The gateway SHALL authenticate the owner and reject a repeated recoveryKey before using a recovery key or contacting the backup server. It SHALL preserve the existing media, syntax, schema and recovery errors and protect submitted key values.

#### Scenario: An object includes two occurrences of the recovery key

- **GIVEN** a signed-in owner with a connected synthetic Matrix session
- **WHEN** a request repeats recoveryKey literally or through a JSON escape, in either value order or with identical values
- **THEN** the gateway rejects the object without a backup request or disclosure of either value

#### Scenario: A restore has no authority or valid key

- **WHEN** an anonymous caller, a different owner without the connected session or an owner with a malformed key requests restoration
- **THEN** no request reaches the connected owner's backup
- **AND** schema errors and invalid content types retain their existing responses

#### Scenario: The backup version lacks the matching public key

- **WHEN** an owner submits one valid synthetic key and the version response omits the public key
- **THEN** restoration fails after the version check without downloading any sessions

#### Scenario: One matching backup restores a pending message

- **GIVEN** an encrypted message that the signed-in owner cannot yet read
- **WHEN** one valid key matches the version response and the fake server returns the encrypted session
- **THEN** the gateway requests only that version, returns success, notifies the owner and makes the expected message readable
