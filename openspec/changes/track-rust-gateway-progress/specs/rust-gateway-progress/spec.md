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

### Requirement: Guard injected local UTCP discovery
The test transport SHALL only request a plain GET for its current owner at the supplied loopback listener.

#### Scenario: Explicit local request
- **WHEN** the current owner requests a matching local URL and receives a successful response
- **THEN** pass the bounded reply to the existing review without registering tools

#### Scenario: Invalid request or response
- **WHEN** the owner or endpoint differs, cancellation occurs, a redirect arrives or the body exceeds 2000000 bytes
- **THEN** reject the result and never follow a redirect

#### Scenario: Startup isolation
- **WHEN** startup encounters an approved localhost manual
- **THEN** report offline intake without contacting the listener

### Requirement: Offline API-key header review
The test harness SHALL compare owner-bound API-key shorthand normalization with TypeScript without enabling authenticated startup.

#### Scenario: Mapped shorthand
- **WHEN** an injected tool declares X-API-Key and an ordinary header under mapped shorthand
- **THEN** remove the credential header from header fields, properties and required names irrespective of case, retain ordinary fields and match the placeholder digest across synthetic secret changes

#### Scenario: Missing authority
- **WHEN** the owner differs or authentication or its mapping is absent
- **THEN** reject the offline comparison

#### Scenario: Authenticated startup
- **WHEN** startup encounters the mapped authenticated configuration with saved approval
- **THEN** keep it unsupported, contact no listener and omit the mapping from diagnostics

### Requirement: UTCP batch collision protection
The offline UTCP registration path SHALL validate the whole batch before changing the registry.

#### Scenario: Name conflict or missing approval
- **WHEN** qualified names collide within a batch or with a native or compatibility entry, the owner differs or approval is stale
- **THEN** leave the registry unchanged

#### Scenario: Approved batch
- **WHEN** the current owner presents an approved batch of distinct names in the isolated registry
- **THEN** register external high-risk tools with dangerous consent and owner metadata using inert handlers

#### Scenario: Saved batch
- **WHEN** the binary starts with persisted tools and a saved approval digest
- **THEN** reject the persisted descriptors and stay offline

### Requirement: Scoped UTCP cleanup
The isolated registry SHALL revoke only the installed handles for the authorized manual.

#### Scenario: Reconnect and review
- **WHEN** an authorized reconnect starts and later returns changed definitions
- **THEN** immediately remove previous registrations, preserve replacements and require new approval

#### Scenario: Unauthorized reconnect and removal
- **WHEN** another owner requests cleanup
- **THEN** leave the existing tools and pending attempt intact

#### Scenario: Removal during discovery
- **WHEN** an owner removes a manual before discovery finishes
- **THEN** discard late results and prevent further registration through the removed slot

### Requirement: Shared UTCP startup selection
Startup diagnostics and isolated discovery SHALL use the same validated manual selection.

#### Scenario: Duplicate across owners
- **WHEN** another owner has the same manual ID even on a disabled row
- **THEN** exclude both entries in either order and report only enabled entries as unsupported

#### Scenario: Independent manual
- **WHEN** a unique enabled plain manual appears alongside ambiguous and disabled entries
- **THEN** retain it for offline review, allow only its owner to begin the isolated attempt and keep the binary offline

### Requirement: Offline OpenAPI GET review
Isolated discovery SHALL match the TypeScript approval digest for a supported plain GET document.

#### Scenario: Local discovery
- **WHEN** a loopback fixture serves a plain OpenAPI GET
- **THEN** compare the converted digest against the real TypeScript client and require review after a description change

#### Scenario: Unsupported document
- **WHEN** a document contains credentials, unexpected fields, mixed formats or an unsafe server
- **THEN** reject it before approval without invoking a tool or enabling production discovery

### Requirement: Approved descriptor registration
The isolated registry SHALL consume the exact tool batch used for approval.

#### Scenario: Approved OpenAPI GET
- **WHEN** the current owner attempt matches the approved digest
- **THEN** register the same qualified name and dangerous consent level as TypeScript with an inert handler

#### Scenario: Rejected registration
- **WHEN** a result is stale, changed, malformed or conflicts with an existing tool
- **THEN** leave the registry unchanged and keep production startup offline

### Requirement: Owner-only startup variable lookup
Isolated startup review SHALL resolve variables only from the configured owner's API keys.

#### Scenario: Explicit namespaced mapping
- **WHEN** a variable has both namespaced and short mappings
- **THEN** prefer the exact mapping even when its credential is missing

#### Scenario: Absent owner credential
- **WHEN** only another owner, a global row or a different secret type has the key
- **THEN** fail review without prompting or using fallback credentials

### Requirement: Stored credential rejection
Startup diagnostics SHALL exclude templates containing literal credentials from missing-mapping counts.

#### Scenario: Mixed persisted rows
- **WHEN** the TypeScript writer stores a plain GET, an unmapped placeholder and a row with both a literal credential and a missing variable
- **THEN** count only the placeholder row as missing a mapping, keep both nonplain rows unsupported and disclose no configuration data

### Requirement: Desktop notification isolation
The gateway SHALL keep the desktop worker notification off the paired node and owner sockets.

#### Scenario: Worker sharing changes twice
- **WHEN** a paired desktop sends node.hello with sharing off, on and off
- **THEN** the owner receives node.updated and nodes.permissions with terminal access denied each time
- **AND** neither socket receives resource.worker-changed during the observed sequence

### Requirement: Approved tool metadata
An isolated registration SHALL preserve the approved tool schema, discovery metadata, owner and dangerous consent level.

#### Scenario: An approved GET operation is registered
- **WHEN** both gateways review the fixture and its matching digest
- **THEN** the Rust registration matches the TypeScript definition including parameters and aliases
- **AND** no tool is invoked

### Requirement: Deferred model selection
The Rust registry SHALL exclude UTCP and core tools from automatic deferred selection before ranking.

#### Scenario: An approved tool matches the query
- **WHEN** an approved UTCP tool, a core tool and an eligible external tool match
- **THEN** only the eligible external tool is selected
- **AND** disabling it leaves no selection while the approved definition stays registered

### Requirement: Owner scoped registered discovery
Registered list and search SHALL restrict UTCP definitions to the matching nonempty execution user and valid UTCP owner metadata before ranking.

#### Scenario: Discovery through chat or MCP
- **WHEN** an owner, another user or an anonymous caller requests list or search
- **THEN** only the owner sees the enabled UTCP tool even if another caller supplies its owner ID in input
- **AND** disabled tools and tools missing owner metadata remain hidden

### Requirement: Catalog owner visibility
The registered catalog SHALL apply UTCP ownership to page totals, tool details and search for agent and MCP callers.

#### Scenario: An owner or another user requests the settings page
- **WHEN** a caller searches for an approved tool and includes its owner ID in input
- **THEN** only an authenticated matching owner can see the tool
- **AND** disabled or out-of-scope tools remain unavailable to that owner

### Requirement: UTCP call checks before discovery
The isolated native path SHALL reject unauthorized or unavailable manuals before opening a client.

#### Scenario: An MCP caller lacks settings access
- **WHEN** the owner calls an approved manual through MCP without verified settings access
- **THEN** the call fails before client creation even with settings access claimed in tool input
- **AND** missing, disabled, foreign, unapproved and reconnecting manuals also fail before opening

### Requirement: UTCP review after opening
The offline harness SHALL reject stale responses and revoke current registrations on changed definitions.

#### Scenario: An approved manual changes during review
- **WHEN** an opened manual returns after configuration replacement or during reconnection
- **THEN** the result is stale and leaves newer registrations intact
- **AND** a current response with changed definitions requires review and removes only its own registrations without execution

### Requirement: Explicit UTCP review
Offline review SHALL require an explicit owner decision and unchanged pending definitions before advancing to storage checks.

#### Scenario: Consent becomes invalid before storage
- **WHEN** consent is denied, automatic or cancelled
- **THEN** the review stops before a second load
- **AND** cancellation during reload or changed definitions prevent advancement even after explicit consent

### Requirement: Guard the offline approval candidate
The isolated review SHALL preserve unrelated entries and reject stale configurations before producing an updated snapshot.

#### Scenario: Manager or saved manual changed
- **WHEN** an equivalent replacement object or differently ordered stored manual is supplied
- **THEN** no candidate is returned

#### Scenario: Original configuration remains current
- **WHEN** the owner approves unchanged definitions and the original configuration matches the saved entry
- **THEN** only the matching manual gains the digest in the candidate snapshot

### Requirement: Recheck approved manual on reconnect
The offline review SHALL require a successful fresh load with matching definitions after approval before reporting a matching tool count.

#### Scenario: Reconnect fails or definitions change
- **WHEN** a saved approval is followed by a failed connection or a newly pending digest
- **THEN** the approval remains saved and the review reports no success

#### Scenario: Reconnect succeeds
- **WHEN** the owner reconnects with the approved definitions
- **THEN** the review reports the approved tool count without executing tools

#### Scenario: An approved name is occupied by another tool
- **WHEN** an approved reconnect encounters a registry collision
- **THEN** the offline review reports failure, preserves the existing tool and saved approval, and installs no partial batch

#### Scenario: An approved manual is removed or dropped
- **WHEN** a different user attempts removal after a successful offline approval
- **THEN** the installed tools remain available to their owner
- **AND** owner removal or disposal releases the original registrations while preserving same-name replacements

### Requirement: Offline UTCP listing
The native interactive tool SHALL return only the authenticated caller’s supported manual metadata.

#### Scenario: Another owner is requested in arguments
- **WHEN** an authenticated caller lists manuals with a different owner ID in input
- **THEN** only their own unambiguous supported entries appear, including disabled ones, with disconnected status and zero tools
- **AND** no templates, vault keys or digest values are disclosed

### Requirement: Scoped manual discovery
The local MCP adapter SHALL expose manual listing only to authenticated explicit sessions under normal tool policy.

#### Scenario: An owner inspects offline manuals
- **WHEN** an owner lists tools for an explicit local session
- **THEN** all and deferred catalogs include the tool and core omits it
- **AND** invocation returns only that owner's supported metadata even with a different owner in arguments

#### Scenario: The caller lacks permission
- **WHEN** the session is inferred or absent, the request uses paired or ACP grants, a handoff excludes the tool or the user disables it
- **THEN** the tool is hidden and invocation cannot return manuals

### Requirement: Recovery checkpoint evidence
The matrix SHALL retain internal checkpoint candidates without claiming that an import test observed a WebSocket frame.

#### Scenario: An internal checkpoint matches the scanner
- **WHEN** chat.shutdown appears in the live gateway scan
- **THEN** the matrix includes it and distinguishes persistence from a broadcast
