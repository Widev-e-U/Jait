## ADDED Requirements

### Requirement: Receive encrypted WhatsApp messages

The Rust gateway SHALL decrypt incoming WhatsApp messages using the room's declared bridge device while retaining the Matrix timeline sender and the original encryption status.

#### Scenario: Bot encrypts on behalf of a contact

- **WHEN** a joined WhatsApp room receives a message from a contact encrypted by that room's bot
- **THEN** the message and preview show the decrypted body, keep the contact's sender ID, report encrypted delivery and allow normal message actions

#### Scenario: Incremental sync and delayed keys

- **WHEN** a later sync omits bridge state or a matching room key arrives after the ciphertext
- **THEN** use the saved room state, retry pending messages and update the existing event without a duplicate or blank body

#### Scenario: Missing bridge session

- **WHEN** a pending WhatsApp session refers to the bot's device and previous requests targeted the contact
- **THEN** request the session from the matching joined bridge device once and bind any forwarded key to the original device

#### Scenario: Bridge state changes

- **WHEN** a gateway resumes from room state saved without the bridge publisher
- **THEN** refresh state without losing the sync position, and use the updated membership to retry cached ciphertext

- **WHEN** a room key arrives in the same sync as a departure
- **THEN** do not use the former membership to decrypt the cached message

#### Scenario: Direct senders and multiple devices

- **WHEN** a missing session belongs to a joined sender's own Matrix device
- **THEN** send the request to that device even in a WhatsApp room

- **WHEN** more than one bridge device is present and the event omits the sender key
- **THEN** leave the message pending until the gateway can identify the right device

#### Scenario: Unexpected sender or key

- **WHEN** the room has no valid matching bridge or the session, sender key or ciphertext fails validation
- **THEN** keep the event unreadable and preserve ordinary Matrix sender checks

#### Scenario: Original encryption status

- **WHEN** encrypted and plaintext messages are read from the cache or history
- **THEN** only encrypted messages report encrypted delivery and only unresolved ciphertext reports a decryption failure
