## ADDED Requirements

### Requirement: Inspect gateway progress
The report SHALL separate interface test mappings from source labels, identify open items and link comparison evidence.
#### Scenario: An inventory changes
- **WHEN** a surface loses its test mapping
- **THEN** the matrix check fails until the report reflects the open item

### Requirement: Reject unsigned overflow
The Rust gateway SHALL reject floating point values at or above two to the power of 64 when converting unsigned inputs.
#### Scenario: Boundary values
- **WHEN** the converter receives the exact unsigned integer maximum and the floating point upper bound
- **THEN** only the integer is accepted

### Requirement: Owner-scoped persona subscriptions
The Rust gateway SHALL reject unexpected mutation fields and return private, owner-scoped subscription lists without webhook secrets.

#### Scenario: An owner previews and creates a webhook
- **WHEN** an owner previews a valid webhook then creates it
- **THEN** preview persists nothing, creation returns the secret once and GET returns the normalized rule without the secret

#### Scenario: Invalid and stale writes
- **WHEN** the request includes unexpected fields or a stale revision
- **THEN** the gateway rejects it with 400 or 409 respectively without changing the subscription

#### Scenario: Foreign account
- **WHEN** another account reads or modifies an owned persona
- **THEN** both operations return 404

### Requirement: Manual persona checks
The gateway SHALL authenticate both check routes and scope checks to the requesting owner.

#### Scenario: Single check
- **WHEN** the owner requests a paused or busy agent
- **THEN** the result reports paused or busy without starting work, and another owner receives 404

#### Scenario: Batch admission
- **WHEN** the owner requests all agents
- **THEN** return 202 with queued, skippedPaused, skippedBusy and skippedInProgress counts and serialize admitted checks

#### Scenario: Halt
- **WHEN** the owner halts agents
- **THEN** cancel their pending checks and reject both triggers with 409 and the agent-self-check action

#### Scenario: Model failure and concurrent triggers
- **WHEN** a single manual check has no usable decision or execution backend
- **THEN** return 502 without claiming idle or creating a placeholder thread
- **WHEN** a batch is waiting for a model decision
- **THEN** a second trigger for the same agent reports in_progress and a second batch counts it as skippedInProgress

#### Scenario: Literal profile ID
- **WHEN** a user saves or deletes an agent named self-check
- **THEN** the batch POST route preserves both existing profile methods

### Requirement: Offline migration report
The generator SHALL produce and check a standalone browser report with the current totals, gaps, source reviews, comparison evidence and searchable inventory.

#### Scenario: Reader opens the downloaded page
- **WHEN** a reader opens the HTML without a gateway connection
- **THEN** the summary and open items are visible and the reader can search for a contract and its test evidence

#### Scenario: Reader opens the local matrix
- **WHEN** a reader visits the loopback report URL
- **THEN** the browser renders the current HTML directly and other project paths are unavailable

### Requirement: Shared self-check admission
The scheduled runner SHALL prevent overlapping manual decisions for the same owner and agent.

#### Scenario: An agent is under scheduled review
- **WHEN** an owner and another user request a check while the scheduled model is deciding
- **THEN** the owner sees in_progress, the other user receives 404 and the model receives no duplicate decision

#### Scenario: Direct chat starts during a decision
- **WHEN** a chat starts for the same owner and agent before the decision returns
- **THEN** the gateway defers the check until that turn finishes, regardless of unrelated active personas

### Requirement: Network matrix
Proxy mode SHALL serve the matrix only for the configured peer and hostname.

#### Scenario: Reader opens the LAN page
- **WHEN** a LAN reader follows the HTTPS link
- **THEN** the matrix opens over trusted TLS and direct backend requests and unrelated paths are denied

### Requirement: Translation map
Readers SHALL see square cells with red for untranslated, blue for work in progress, and green for a finished improvement over TypeScript.

#### Scenario: Reader investigates a cell
- **WHEN** a reader selects a square with the keyboard, mouse or touch
- **THEN** the report shows its name, status and evidence, and a test mapping alone never earns green

### Requirement: Scheduled supervised execution
The scheduler SHALL start a fresh supervised local Jait turn for an eligible unassigned agent without granting tools or relaxing public handoff restrictions.

#### Scenario: An update is due
- **WHEN** a scheduled decision requests an update and the owner and profile are still eligible
- **THEN** the assigned model sees bounded evidence, no tools and a private instruction, and the owner sees the completed thread once

#### Scenario: Authority changes
- **WHEN** the profile changes, the owner halts, or the scope changes before admission
- **THEN** the scheduler refuses the stale turn

### Requirement: All-green goal
The goal SHALL count only finished, tested advantages over TypeScript across all map squares.

#### Scenario: An improvement changes
- **WHEN** compared code or its evidence changes after review
- **THEN** the square loses green credit until the comparison is verified again and the interface inventory remains intact

### Requirement: Responsibility webhook
The gateway SHALL authenticate fresh responsibility events for enabled owners and deliver private work without exposing secrets or tools.

#### Scenario: An invalid request arrives
- **WHEN** the payload exceeds 8192 bytes, violates the strict schema, is stale or lacks valid credentials
- **THEN** return 413 for excess size, 400 for invalid events before authentication, or 401 for denied events, without ingesting work

#### Scenario: Duplicate event and private execution
- **WHEN** an authorized event arrives twice for an active webhook
- **THEN** acknowledge both and expose one completed private result to the owner, with no tool access or webhook token in the model request

#### Scenario: A paused responsibility
- **WHEN** an otherwise authorized event arrives after pause
- **THEN** reject it with 401

### Requirement: Terminal completion evidence
The matrix SHALL distinguish session-scoped WebSocket notices from inline stream delivery.

#### Scenario: An idle chat receives a result
- **WHEN** a yielded terminal command settles outside a live turn
- **THEN** the owning client receives message.system-notice with its session ID and can read the stored receipt

#### Scenario: A turn is active
- **WHEN** the command settles during a live turn
- **THEN** the stream delivers terminal_notice without launching a second turn

### Requirement: Desktop worker refresh
The gateway SHALL replace advertised worker capabilities on repeated registration without granting terminal access.

#### Scenario: A paired desktop stops sharing
- **WHEN** a desktop advertises sharing and then sends node.hello without the sharing capability
- **THEN** the owner sees the updated tool list and terminal permission stays off

### Requirement: Preserve loop guard state
The Linux chat factory SHALL supply the same state directory to chat settings and the loop guard.

#### Scenario: Worker verification builds the gateway
- **WHEN** a gateway starts with a configured state directory
- **THEN** the loop guard can check its saved baseline and chat settings retain the configured path

### Requirement: Offline UTCP startup diagnostics
Rust SHALL inspect the state directory for UTCP configuration without connecting, fetching secrets or publishing tools. Diagnostics SHALL omit user data.

#### Scenario: Mixed manual configuration
- **WHEN** an enabled owner-bound GET manual appears alongside disabled and unsupported entries
- **THEN** the gateway stays healthy and reports only aggregate offline and unsupported counts without contacting any manual

#### Scenario: Unreadable or malformed configuration
- **WHEN** the configuration cannot be read safely or parsed
- **THEN** startup continues with a generic diagnostic and no configuration contents

### Requirement: Offline UTCP digest comparison
Rust SHALL reproduce the reviewed TypeScript fixture digests without granting access.

#### Scenario: Nested tool definitions
- **WHEN** a fixture contains mixed case, punctuation, numeric keys and ordered arrays
- **THEN** the digest matches TypeScript and reversing an input array changes the digest

#### Scenario: Stored digest at startup
- **WHEN** the offline reader encounters a manual with a stored digest
- **THEN** it remains offline without disclosing the digest

### Requirement: Offline mapping diagnostics
Startup SHALL count enabled unsupported manuals with missing template mappings without resolving secrets or disclosing identifiers.

#### Scenario: Mixed placeholders
- **WHEN** a manual contains repeated missing variables alongside direct and namespaced mappings
- **THEN** count the manual once, ignore strings containing $ref and keep it offline

#### Scenario: Excess nesting
- **WHEN** template depth exceeds 32
- **THEN** leave the manual unsupported without reporting a partial scan

### Requirement: Owner-bound UTCP loader inputs
Offline startup SHALL isolate malformed owner and vault configuration before checking placeholder presence.

#### Scenario: Mixed loader inputs
- **WHEN** a valid manual appears alongside invalid identifiers, absent owners or invalid vault key references
- **THEN** count invalid enabled rows as unsupported without exposing details or scanning their missing mappings

#### Scenario: Key boundaries
- **WHEN** a vault key exceeds 128 UTF-16 code units, has surrounding whitespace or contains a Unicode category C character
- **THEN** exclude the row from the mapping scan

### Requirement: UTCP transport isolation
Offline startup SHALL omit unsupported transport and authentication flows from missing mapping counts.

#### Scenario: Mixed templates
- **WHEN** a supported HTTP template and rejected protocol or nested auth templates all reference missing variables
- **THEN** count only the supported template toward missing mappings and keep the listener idle

### Requirement: Offline UTCP discovery review
Rust SHALL distinguish stale, malformed, changed and matching plain HTTP replies without granting access.

#### Scenario: Superseded attempt
- **WHEN** a second attempt starts or an owner configuration is replaced
- **THEN** discard the old reply without consuming the current attempt

#### Scenario: Invalid response
- **WHEN** tools are absent, empty, duplicated, above 1000, malformed or use unsupported templates
- **THEN** reject the entire response before digest comparison

#### Scenario: Saved response injection
- **WHEN** configuration embeds tools, a manual or a pending digest
- **THEN** exclude that row from offline candidates without connecting or logging definitions
