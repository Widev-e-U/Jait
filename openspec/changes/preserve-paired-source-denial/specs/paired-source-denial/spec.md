## ADDED Requirements

### Requirement: Paired chat source denial
The gateway SHALL report a blocked paired read as a failed tool result with the fixed account policy message.

#### Scenario: Owner restricts a source
- **WHEN** the current account rule prevents a paired chat read
- **THEN** the device receives no read and chat receives the policy refusal without file contents

#### Scenario: Authorized retry
- **WHEN** the restriction is removed and the account and device grant still authorize the read
- **THEN** a fresh request can return the paired file
