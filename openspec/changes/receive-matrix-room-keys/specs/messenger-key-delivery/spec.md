## ADDED Requirements
### Requirement: Receive Matrix room keys
Messenger SHALL authenticate Matrix Olm deliveries and retry cached messages when keys arrive.
#### Scenario: Late key
- **WHEN** a signed key arrives after an encrypted message
- **THEN** the matching cached message becomes readable without reconnecting
#### Scenario: Wrong recipient
- **WHEN** a key names another recipient
- **THEN** Messenger rejects it
#### Scenario: Earlier cache without ciphertext
- **WHEN** a joined room has locked messages saved without encrypted payloads
- **THEN** sync retrieves matching events from the same homeserver in bounded batches and retains pending ciphertext across restarts
