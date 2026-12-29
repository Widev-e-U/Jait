## ADDED Requirements

### Requirement: Maintain a local speaker session

The bridge SHALL renew its local file-backed session while it is valid independently of device and WebSocket reconnections.

#### Scenario: An idle socket stays open or the box goes offline
- **WHEN** the current login enters its last two days while the bridge is running
- **THEN** the bridge requests renewal even without a voice connection attempt
- **AND** concurrent reconnects share the same renewal attempt

#### Scenario: A renewal temporarily fails
- **WHEN** the gateway does not issue a replacement but still accepts the original account
- **THEN** the bridge retains the usable session and retries after a bounded delay
- **AND** a replacement file is not held back by the previous session's delay

#### Scenario: A turn overlaps renewal
- **WHEN** a new session is verified during conversation or playback
- **THEN** the bridge preserves that turn and rotates the connection when idle
- **AND** the next connection and reasoning requests use the same verified login

### Requirement: Preserve account and credential boundaries

The bridge SHALL only install an owner-private replacement that Jait verifies for the original account.

#### Scenario: A session is genuinely invalid
- **WHEN** the credential has expired or Jait rejects that account session
- **THEN** the bridge does not treat the expired or rejected bearer as authorization
- **AND** a verified replacement is picked up without restarting the bridge

#### Scenario: A replacement fails validation or the owner signs in concurrently
- **WHEN** the response is malformed, changes owner, fails account verification or the original file has changed
- **THEN** the bridge preserves the on-disk session and logs no credentials

### Requirement: Reauthorize an expired local speaker with the owner's approval

The Linux Rust gateway SHALL allow its signed-in owner to replace a previously issued, expired local speaker session with a new session for that same owner via a separately approved settings action.

#### Scenario: An existing speaker has been offline longer than the session lifetime
- **WHEN** the current gateway owner approves the renewal in a personal chat and the private speaker record still matches the reviewed account and file
- **THEN** the gateway writes a fresh session to the existing private speaker file
- **AND** neither the review nor the result discloses a credential
- **AND** the expired bearer remains unusable for ordinary authentication and refresh

#### Scenario: The caller has no authority or the target is unsafe
- **WHEN** the caller is not the gateway owner, the record belongs to a different account, its signature is invalid or its location is unsafe
- **THEN** the gateway refuses the action without issuing a new session

#### Scenario: Approval is declined or no longer applies
- **WHEN** approval is declined or the reviewed file, user or chat changes before publication
- **THEN** the gateway leaves the speaker file untouched

#### Scenario: An owner asks to reconnect the speaker
- **WHEN** a caller looks up speaker renewal in the capability catalog
- **THEN** the account feature is prioritized and only available settings tools are referenced
