## ADDED Requirements
### Requirement: Deliberate password entry
Jait SHALL support user-authorized password entry in the shared browser across sites and keep password values out of browser snapshots.

#### Scenario: Explicit password fill
- **WHEN** a user supplies a password and authorizes its use for a verified destination, account and purpose
- **THEN** the browser can fill a unique, visible, editable password input without requiring manual re-entry

#### Scenario: Mismatched field
- **WHEN** password mode targets a different kind of field or the target changes during focus
- **THEN** the browser rejects the fill before writing the password

#### Scenario: Ordinary typing
- **WHEN** the caller omits password mode
- **THEN** ordinary text fields remain usable and password and file inputs reject the fill

#### Scenario: Private tool arguments
- **WHEN** a caller supplies a password directly to the browser typing tool
- **THEN** the browser receives the supplied value and the gateway masks it in the approval preview, tool history and audit record

#### Scenario: Ambiguous input
- **WHEN** a caller supplies both ordinary text and a password
- **THEN** the browser rejects the call without filling the field

### Requirement: Context-sensitive assistance
Jait SHALL assess the purpose, destination, account and likely impact before using a password and preserve existing consent and browser controls.

#### Scenario: Unclear or potentially harmful request
- **WHEN** the intended use is unclear, the destination is unexpected or the action may harm the user
- **THEN** Jait pauses before entering credentials and asks for clarification as appropriate

#### Scenario: Limited tool access
- **WHEN** a chat has browser capture tools without permission to type
- **THEN** its instructions do not offer automated password entry

#### Scenario: Manual entry
- **WHEN** the user prefers private entry or needs to complete a challenge
- **THEN** Jait can hand control to the user
