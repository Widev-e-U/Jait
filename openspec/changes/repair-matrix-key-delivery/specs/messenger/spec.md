## ADDED Requirements
### Requirement: Matrix key interoperability
Messenger SHALL distribute keys and request missing keys using Matrix wire formats.
#### Scenario: Previously shared key
- **WHEN** a room was marked shared using legacy delivery
- **THEN** the next send delivers a signed key over standard Olm before sending ciphertext
#### Scenario: Missing key
- **WHEN** a joined room has a pending encrypted event
- **THEN** request its session with a standard request body and deduplicate successful requests
#### Scenario: Key returned by original sending device
- **WHEN** the original device returns an explicitly requested session in a forwarded key envelope
- **THEN** validate the original sender and session before retrying the pending event
#### Scenario: Backup recovery
- **WHEN** the local account and Matrix identity differ
- **THEN** open history with the connected Matrix identity
