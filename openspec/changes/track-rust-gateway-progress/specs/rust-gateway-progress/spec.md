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

### Requirement: Browser pairing routes
The inventory SHALL retain the pairing base and request paths.

#### Scenario: An encoded request ID selects a device approval
- **WHEN** the approval page loads or decides a request
- **THEN** the request-specific path remains visible alongside the base and additional dynamic calls require review

#### Scenario: Another route has a parameter in a different position
- **WHEN** the client reads and decides pairing requests
- **THEN** separate GET and POST candidates cannot match a credential endpoint

### Requirement: Terminal session list review
The review SHALL verify both URL forms used by the terminal client.

#### Scenario: An approved node lists chats in a folder
- **WHEN** a scoped client requests sessions for a project
- **THEN** the terminal-chat path carries the encoded project path and bounded active-session query
- **AND** an ordinary client retains the standard session URL without the project path

#### Scenario: Scoped and ordinary session listings share a client call
- **WHEN** the inventory reviews the CLI list request
- **THEN** it retains the ordinary GET and records a separate GET /api/terminal-chat/sessions
- **AND** scoped coverage requires a binary check that excludes sessions from another folder

### Requirement: Internal shutdown checkpoint
The gateway SHALL keep recovery checkpoints private when an owner reconnects.

#### Scenario: An imported interrupted turn completes
- **WHEN** the owner replays the recovered turn and subscribes to the session after restart
- **THEN** replay reaches completion and the owned subscription is hydrated
- **AND** neither response exposes chat.shutdown

### Requirement: Paired terminal credential separation
The gateway SHALL refuse a scoped chat token presented for WebSocket authentication.

#### Scenario: An approved terminal presents the wrong credential
- **WHEN** the terminal supplies its chat-only token to the gateway socket
- **THEN** the gateway sends UNAUTHORIZED and closes with code 4001
- **AND** the separate node credential still authenticates

### Requirement: Manual metadata across restart
The gateway SHALL preserve manual isolation and disabled tool policy after restart.

#### Scenario: An owner reconnects with saved manuals
- **WHEN** a gateway starts with an owner manual, a disabled manual and another owner's manual
- **THEN** authenticated listing returns only the owner's saved metadata and leaves the file unchanged
- **AND** disabling the listing tool persists on a subsequent restart while the owner session remains usable

### Requirement: Named loopback manuals
UTCP SHALL classify a named localhost manual as local without granting network access.

#### Scenario: An owner selects a named loopback service
- **WHEN** a plain manual uses a subdomain of localhost
- **THEN** startup counts the manual offline and the injected review pins that hostname to the test listener
- **AND** a remote manual cannot select that target and HTTP lookalike domains remain unsupported

### Requirement: Address validation before discovery
The UTCP discovery transport SHALL reject the entire resolution if any answer violates the target policy.

#### Scenario: Mixed address families or scopes
- **WHEN** a public hostname resolves to both public and loopback addresses in either order
- **THEN** reject the result before connection
- **AND** reject a named local service with any nonlocal answer, unexpected port or more than 32 addresses

### Requirement: Internal WebSocket evidence
The inventory SHALL validate exclusion tests separately from broadcast mappings.

#### Scenario: An internal candidate has a binary privacy check
- **WHEN** a reviewed test excludes the shutdown checkpoint or desktop notification from the observed socket traffic
- **THEN** retain the candidate, its status and denominator and identify the exclusion test separately
- **AND** reject missing or ignored tests and conflicting positive mappings

### Requirement: Method-aware inventory regression
The regression SHALL check both unique client paths and the complete reviewed method and path pairs.

#### Scenario: An approval URL supports two methods
- **WHEN** a single browser path has GET details and POST decisions
- **THEN** count both operations and fail on missing, duplicate or unreviewed methods

### Requirement: Saved API-key header metadata
The disconnected listing SHALL include the authenticated owner's saved default API-key header manual without revealing its secret mapping.

#### Scenario: An owner lists saved header manuals
- **WHEN** a GET template has identical default header placeholders for discovery and tools and a mapped JAIT_API_KEY
- **THEN** HTTP and MCP return the variable name and disconnected metadata only
- **AND** skip conflicting, literal, unmapped or foreign header rows without connecting, accessing secrets or registering tools

### Requirement: Terminal approval client coverage
The inventory SHALL cover the terminal approval module's relative request paths and keep settings and polling distinct.

#### Scenario: An existing approval is checked or an outstanding request is polled
- **WHEN** the client checks terminal settings with the chat token or polls the request ID with the polling token
- **THEN** track GET settings and POST polling separately and require reviewed binary evidence for each
- **AND** verify that revocation denies both operations and that an unexpected server failure does not silently invalidate saved approval

### Requirement: Explicit local startup review
An operator MAY select one exact unapproved local GET manual for review while default startup SHALL remain offline.

#### Scenario: Matching owner and manual
- **WHEN** the explicit local selector matches one eligible row owned by a current user and a bounded response contains valid tools
- **THEN** report connected with review required and zero tools only for that unchanged owner row
- **AND** leave the file, secrets, approval and tool registry untouched

#### Scenario: Authority is absent or stale
- **WHEN** the selector, owner, endpoint or saved state fails validation
- **THEN** never expose a pending result for that row or contact an unselected address

### Requirement: Changed definitions after saved local approval
The local review SHALL require an exact saved approval selector to fetch a previously approved row.

#### Scenario: An approved local manual has changed
- **WHEN** the operator selects the saved owner, manual, URL and approvedToolDigest and the response has a different tool digest
- **THEN** the owner's listing retains approved true, shows reviewRequired true and reports zero tools
- **AND** leave the saved configuration untouched and register no tools

#### Scenario: Approval selection is stale
- **WHEN** the stored digest is absent, malformed or different from the explicitly requested digest, or a saved approval lacks a corresponding selector digest
- **THEN** make no request for that row

### Requirement: Confirm unchanged approved definitions
The review-only gateway SHALL report a completed exact approval match to the operator without publishing tools.

#### Scenario: An approved local manual is unchanged
- **WHEN** a selected local review completes with the saved digest
- **THEN** emit one utcp.review-matched diagnostic without owner, manual, URL, digest or tool data
- **AND** keep the row approved and disconnected with zero tools, no pending review and unchanged saved contents

#### Scenario: A review needs approval
- **WHEN** the definitions changed or the manual lacks approval
- **THEN** leave the existing pending review behavior intact and emit no match diagnostic

### Requirement: Preserve reviewed UTCP inputs
The native registry SHALL prevent UTCP schemas from changing approved JSON before dispatch.

#### Scenario: A schema requests coercion
- **WHEN** validation would convert a reviewed string to a number or boolean
- **THEN** reject the UTCP call without invoking its handler or changing the caller input

#### Scenario: An input already has the required types
- **WHEN** an isolated UTCP registry entry receives valid typed arguments
- **THEN** pass those arguments unchanged to its test handler
- **AND** preserve existing MCP rejection messages and ordinary built-in coercion

### Requirement: Discard superseded local discovery
Rust SHALL recheck the selected saved manual after local discovery before reporting a match or pending review.

#### Scenario: The saved manual changes during discovery
- **WHEN** a loopback response is held until the selected manual changes
- **THEN** discard the result and emit only a fixed utcp.review-stale completion diagnostic without manual data
- **AND** restoring the original row after completion reveals no pending review or executable tool

#### Scenario: The selection is still current
- **WHEN** the complete selected row still matches at completion
- **THEN** keep the matching and changed-definition review behavior

### Requirement: Count the responsibility runner once
The inventory regression SHALL distinguish the responsibility runner from each job's authorization timer.

#### Scenario: Review the live background services
- **WHEN** the inventory scans the current gateway
- **THEN** require exactly 41 services including a single agentResponsibilityRunner startup timer
- **AND** check the separate execution timer in the reviewed exclusions

### Requirement: Check UTCP ownership at dispatch
The local registry owner SHALL reject UTCP calls without matching authenticated user and owner metadata.

#### Scenario: Direct invocation bypasses discovery
- **WHEN** another user submits the owner's identifier in arguments or the authenticated identity or owner metadata is missing
- **THEN** the UTCP handler receives no call

#### Scenario: Matching owner reaches a test handler
- **WHEN** the execution user matches a UTCP definition with valid owner metadata in an isolated registry
- **THEN** dispatch the in-memory handler once and preserve ordinary built-in dispatch
- **AND** keep configured manuals unpublished

### Requirement: UTCP settings access on direct dispatch
The local registry SHALL reject MCP calls to UTCP handlers without authenticated UTCP settings access.

#### Scenario: An owner submits settingsAccess as input
- **WHEN** an owner sends a direct MCP call with a settings flag in the tool arguments or uses the account-only origin
- **THEN** return the settings context error without invoking the handler
- **AND** keep authenticated manual listing available under the existing visibility rules

#### Scenario: A different MCP user calls by name
- **WHEN** the execution user differs from the manual owner
- **THEN** return the ownership error before checking settings

### Requirement: Unique approved UTCP names
Opt-in local startup review SHALL reject a matching approved batch with duplicate normalized tool names.

#### Scenario: Prefixed and bare names collide
- **WHEN** an approved fixture manual returns ping and fixture.ping
- **THEN** report a collision without identifiers, approval confirmation, file changes or publication
- **AND** keep ordinary matching, changed and stale review results distinct

### Requirement: Owner-visible UTCP collision status
The local review listing SHALL distinguish a rejected approved batch from a disconnected manual.

#### Scenario: An owner lists an unchanged rejected row
- **WHEN** the approved fixture has colliding names
- **THEN** the owner sees error status and the normalized tool collision with zero tools, saved approval and no pending review
- **AND** other owners receive no row and changing the saved configuration hides that error

#### Scenario: Untrusted tool name
- **WHEN** the collision name contains unsafe text or exceeds the identifier limit
- **THEN** omit that name from the owner error and diagnostic

### Requirement: Recognize namespaced header metadata
The authenticated list SHALL recognize the exact effective API key variable without resolving credentials.

#### Scenario: An owner saves a namespaced header
- **WHEN** team_api uses only team__api_JAIT_API_KEY for its standard API key header
- **THEN** the owner sees the disconnected manual and variable name without its vault key or a network request
- **AND** unrelated namespaces and other owners remain excluded

### Requirement: Check one configured owner credential offline
An explicitly selected startup check SHALL use the owner's mapped API key without prompts, network requests or registration.

#### Scenario: An exact key is missing
- **WHEN** a selected enabled header manual has a missing exact key and an available short key
- **THEN** only the matching owner's unchanged manual shows a generic error without the vault key or value

#### Scenario: The exact owner credential exists
- **WHEN** the owner saves the exact key and restarts the check
- **THEN** the manual stays disconnected with no error and no tools
- **AND** completion diagnostics reveal neither outcome nor manual details

### Requirement: Failed local discovery
Rust SHALL distinguish a failed selected startup review from an unattempted connection for its owner.

#### Scenario: An approved local manual returns a server error
- **WHEN** the selected endpoint returns HTTP 503
- **THEN** the unchanged owner listing shows a generic error, zero tools and the saved approval
- **AND** no response details reach the listing, no tool is published and replacement clears the error
- **AND** a failure arriving after replacement is discarded

### Requirement: Approved metadata validation
The selected Rust startup review SHALL check the metadata of each approved descriptor before reporting a match.

#### Scenario: An approved second descriptor contains an object instead of a list of tags
- **WHEN** a saved approval matches both returned descriptors but the second tool cannot be wrapped
- **THEN** the owner sees a generic discovery error, no match is reported and neither tool is published
- **AND** the approval remains saved and a different digest still requires review

### Requirement: Invalid manual tool names
Rust SHALL explain duplicate or empty raw names in a selected local manual to its owner.

#### Scenario: An invalid tool name arrives with a saved approval
- **WHEN** a selected HTTP manual returns two identical names or an empty name
- **THEN** the matching owner sees the fixed TypeScript validation error before digest review
- **AND** no tool appears, no approval changes and no name appears in diagnostics
- **AND** replacing the row removes the error

### Requirement: Ordered local reviews
Startup SHALL keep local reviews opt-in and process eligible selections serially in saved order with independent owner-visible outcomes.

#### Scenario: A failed first manual
- **WHEN** two matching selectors are supplied in reverse order and the first saved manual fails
- **THEN** retain its error and review the second without modifying approvals or registering tools

#### Scenario: Ambiguous or changed selection
- **WHEN** a batch mixes owners, repeats IDs, contains an invalid endpoint or exceeds eight selectors
- **THEN** reject the batch before requests
- **AND** skip individual stale, disabled or mismatched saved rows in valid batches

### Requirement: Isolated terminal forwarding review
The execute wrapper review SHALL exercise SSH forwarding without opening a terminal.

#### Scenario: An SSH target is supplied
- **WHEN** a caller supplies a synthetic SSH target
- **THEN** the wrapper exposes the terminal schema and forwards the unchanged target and context to the mock
- **AND** inner failures still propagate

### Requirement: Unique activity delivery
The Rust gateway SHALL deliver one project activity message to each connected authorized client for a committed activity update.

#### Scenario: An owner also has a stored member row
- **WHEN** a gateway starts with an owner also represented in the project's membership table and an update commits
- **THEN** the owner and current member each receive exactly one activity message
- **AND** outsiders and revoked members receive no activity and an archived project publishes no activity

### Requirement: Current speech hint vectors
The isolated reference review SHALL check the shipped dictation default and preserve the existing configuration controls.

#### Scenario: A speech hint is unset or configured
- **WHEN** the default, custom and whitespace-only configuration is evaluated
- **THEN** the unset case uses the spelling hint, the custom case uses the trimmed override and the whitespace-only case returns an empty dictation hint
- **AND** the Realtime hint stays unset unless an explicit nonempty override exists

### Requirement: Floor plan tool coverage
The matrix SHALL reflect binary-verified portions of the native floor plan tools.

#### Scenario: An existing tool has a source row marked absent
- **WHEN** the binary resolves a scoped floor plan lookup and rejects another root
- **THEN** the source row records the native implementation and the limited binary evidence
- **AND** full verification still requires comparison of each tool operation and result

### Requirement: Preserve notes during floor plan migration
Removing generated guidance SHALL preserve the existing final line endings in the committed notes.

#### Scenario: An existing notes file ends with a newline
- **WHEN** the floor plan build moves a generated block out of that file
- **THEN** the remaining notes retain their final line ending without adding a blank line

### Requirement: Confirm stale mobile push tokens
The gateway SHALL retire a delivery registration only when the notification provider confirms the exact token is unregistered.

#### Scenario: Payload and endpoint failures
- **WHEN** a provider returns a payload error or a 404 with no matching structured error
- **THEN** the gateway reports a failure and retains the registration

#### Scenario: A stale token or a rotated registration
- **WHEN** a 404 identifies the delivered token as unregistered
- **THEN** retire only the original device, owner and token combination
- **AND** keep newer registrations and withhold provider error details

### Requirement: Show private event evidence
The HTML matrix SHALL show a private event's recorded exclusion test in the square and its inventory row.

#### Scenario: An event already has a governed exclusion
- **WHEN** a private event has binary tests demonstrating the exclusion
- **THEN** its square remains visible with the test name and a private event label
- **AND** neither the broadcast mapping nor the green count increases

### Requirement: Retain voice declaration evidence
The coverage inventory SHALL keep the existing voice test cases and record new cases individually.

#### Scenario: An existing voice test file gains cases
- **WHEN** the original declarations are unchanged and their focused checks pass
- **THEN** preserve their existing review states and add each new declaration with pending status

### Requirement: Review the legacy GitHub alias
The isolated reference review SHALL exercise the legacy connection check against the live tool factory.

#### Scenario: An owner checks an agent's connection through the alias
- **WHEN** the legacy name is invoked with an explicit or inferred agent
- **THEN** it uses the owner-scoped connection test and returns its diagnostic
- **AND** the fixture verifies that credential retrieval is never called

### Requirement: Use the authorized root for a blank floor plan field
Direct floor plan status requests SHALL resolve an omitted or blank project field against the authorized session root.

#### Scenario: An approved status request supplies a blank root
- **WHEN** the session has an authorized project folder
- **THEN** the gateway returns the same status as when the caller omits the root
- **AND** an explicit different root remains denied

### Requirement: Check remote executor source directly
The isolated reference review SHALL check remote timeout and node selection through the live module with fixed fixtures.

#### Scenario: An existing translated declaration is pending review
- **WHEN** a reused reference depends on a pending translated declaration
- **THEN** preserve that source case with independent assertions of the same inputs and expected results
- **AND** keep the separate declaration claim pending

### Requirement: Preserve moved remote terminal declarations
The coverage inventory SHALL retain the existing review evidence when an unchanged declaration moves within the same source file.

#### Scenario: An added test shifts existing source locations
- **WHEN** old and current test bodies and suites match exactly
- **THEN** record the live positions, retain their reviewed cases and record the added case as pending

### Requirement: Redact paired terminal credentials before publication
Rust SHALL filter GitHub App tokens from a paired terminal stream before any fan-out or retention.

#### Scenario: An App token crosses output chunks
- **WHEN** a paired terminal sends a token split across frames
- **THEN** live listeners and replay contain one redaction marker and the surrounding text
- **AND** ordinary split text and the existing owner checks are preserved

### Requirement: Apply fresh evidence to unchanged inventory rows
A scoped source report application SHALL preserve the full report validation and update only matching inventory rows.

#### Scenario: A complete report includes a changed inventory row
- **WHEN** an operator selects unchanged-only application
- **THEN** validate the entire report and attach its evidence to matching inventory rows
- **AND** leave the changed source row and all declaration reviews untouched

### Requirement: Refuse steering without a paired provider session
A paired thread's steering request SHALL require a running thread and its existing provider session.

#### Scenario: An owner steers a running thread without a provider session
- **WHEN** a paired thread has no valid persisted provider session
- **THEN** return the thread conflict without issuing a provider operation

### Requirement: Review the newly changed reference behavior
An updated source record for terminal output or GitHub tools SHALL have checks for its changed operation.

#### Scenario: An output token crosses reads or an owner verifies a connection
- **WHEN** the current live source is checked
- **THEN** its fixtures assert streamed redaction or owner-scoped verification as applicable
- **AND** the existing cases and their mutation controls still pass

### Requirement: Finalize the paired assistant activity before consuming queued steering
The gateway SHALL finalize the current paired turn's buffered assistant reply when admitting a queued steering follow-up to that turn.

#### Scenario: An acknowledgment completes a streamed turn with another message queued
- **WHEN** the current paired turn has a partial assistant activity and its completion acknowledgment advances a queued steering message
- **THEN** the committed assistant activity keeps its ID and becomes final before the follow-up user activity is published
- **AND** streamed output from the follow-up starts its own checkpoint

### Requirement: Stop for a retained paired recovery handle

The gateway SHALL let the owner cancel pending recovery when the interrupted paired thread retains the same provider session recorded in the recovery row.

#### Scenario: The paired device is offline

- **WHEN** the owner stops the interrupted thread and its paired device is offline
- **THEN** clear the retained handle and pending recovery locally

#### Scenario: The paired device is connected

- **WHEN** the owner stops the interrupted thread and the bound device is connected
- **THEN** use the existing ownership and agent permission checks before sending the stop request for the stale session
- **AND** accept a reply that the stale session is already gone
- **AND** preserve the newer binding if the stop reply arrives after recovery was rebound

### Requirement: Isolated title generation on a paired device

The gateway SHALL use a temporary supervised provider session with an empty MCP server list when generating a title through an owned account on a paired device.

#### Scenario: The paired provider streams a title

- **WHEN** the selected provider emits assistant tokens for the title
- **THEN** use the resulting title if the chat name is still current and stop the temporary session

#### Scenario: The owner renames the chat while the temporary session starts

- **WHEN** the owner changes the chat name after the startup request is sent
- **THEN** retain the owner's name, skip sending the title prompt and stop the temporary session through its original authorized device connection

### Requirement: Complete saved tool approval route count

The live TypeScript route regression SHALL count each reviewed saved tool approval method and path.

#### Scenario: The approval collection supports multiple methods

- **WHEN** the inventory scans the current consent routes
- **THEN** the exact route total includes the GET, POST and DELETE collection routes and the DELETE route for an individual tool
- **AND** the regression verifies that all four registrations originate in the consent route module

### Requirement: Activate one approved local UTCP tool

Rust SHALL activate one explicitly selected owner-approved parameterless GET descriptor on a literal loopback socket while default startup remains offline.

#### Scenario: An owner discovers and invokes the selected tool
- **WHEN** exactly one activation selector matches an enabled saved manual, the owner exists and discovery matches the exact saved digest
- **THEN** the owner's local registry and HTTP tool catalog expose the definition and the manual lists one connected tool
- **AND** invocation needs an individual owner's decision and accepts only empty arguments before using the same pinned socket
- **AND** a different user, MCP caller or automatic approval cannot dispatch the tool

#### Scenario: The approval becomes stale
- **WHEN** the saved row is edited, disabled or removed, or a fresh manual contains a different tool digest
- **THEN** the gateway rejects dispatch before sending the tool request and withdraws the entry from discovery
- **AND** an unchanged row with changed remote definitions shows review required and zero tools

#### Scenario: An ineligible selector or descriptor
- **WHEN** a second startup selector is configured or a descriptor names a different socket, requests parameters or uses an unsupported protocol
- **THEN** registration is unavailable and no tool request is sent

### Requirement: Activate a same-origin OpenAPI GET

The local activation selector SHALL support a credential-free OpenAPI 3.0.0 document containing one parameterless GET on a distinct path at the selected loopback socket.

#### Scenario: An approved OpenAPI descriptor is unchanged
- **WHEN** discovery converts the GET operation to the TypeScript-approved wire descriptor on the selected socket
- **THEN** the gateway exposes it to the owner and can invoke it after individual consent and digest revalidation

#### Scenario: A server origin or approved definition changes
- **WHEN** the document declares another socket, or a fresh same-origin definition has a different digest
- **THEN** issue no operation request
- **AND** an approved definition with a new digest requires another review and is withdrawn from discovery

### Requirement: Review an authenticated loopback OpenAPI manual

The explicit local review selector SHALL use the selected saved manual's existing owner vault key for one same-origin OpenAPI discovery request. It SHALL require a unique enabled manual, a matching saved approval digest, and the default vault-backed X-API-Key header.

#### Scenario: An approved definition matches after authenticated discovery
- **WHEN** the saved owner key is available and the same-origin OpenAPI GET converts to the approved wire descriptor
- **THEN** the gateway reports a review match without registering or calling the operation
- **AND** the descriptor contains the saved auth placeholder and omits the credential header from tool inputs

#### Scenario: The exact owner credential is unavailable
- **WHEN** the selected mapping has no stored key for the manual owner
- **THEN** the owner sees that the credential is unavailable without an HTTP request or a prompt
- **AND** the gateway does not try another user or a less specific mapping

#### Scenario: The selected manual changes or declares another origin
- **WHEN** the saved row changes during discovery, the approved definition changes, or the document declares a different socket
- **THEN** the gateway withholds a review match and sends no operation request
- **AND** the key is sent only to the original selected socket

### Requirement: Call the approved vault-backed loopback OpenAPI operation

The explicit local activation selector SHALL register the saved owner's approved vault-backed OpenAPI GET for that owner's local chat. Dispatch SHALL require individual consent, a fresh owner key, the current saved manual and a matching discovery digest on the selected socket.

#### Scenario: An owner approves a call after the key rotates
- **WHEN** the owner approves an invocation after storing a new key at the saved vault entry
- **THEN** discovery and the approved operation use the current key on the selected socket
- **AND** the response redacts values that echo the key before returning text or data

#### Scenario: Consent, the key or the reviewed definition changes
- **WHEN** the caller denies consent or lacks ownership or local session access
- **THEN** dispatch is denied before vault or network access for the call
- **WHEN** the key is unavailable after consent
- **THEN** the gateway reports unavailability before opening an HTTP connection
- **WHEN** discovery returns a changed definition
- **THEN** the gateway withdraws the tool before calling the operation

### Requirement: Activate multiple approved local UTCP manuals

The gateway SHALL accept a batch of up to eight unique explicit local activation selectors for one owner. Every selector SHALL include an approval digest and literal loopback endpoint. The gateway SHALL process matching enabled saved manuals in saved order.

#### Scenario: An approved manual fails discovery during startup
- **WHEN** a selected manual fails discovery before two other matching enabled manuals
- **THEN** the gateway records the error and continues discovery in saved order
- **AND** both approved tools become available to the owner under individual consent
- **AND** disabled and unselected manuals receive no requests

#### Scenario: The batch has inconsistent ownership or missing approval
- **WHEN** one selector belongs to another owner or lacks an approval digest
- **THEN** the gateway rejects the activation batch before discovery

#### Scenario: One active tool loses its saved manual
- **WHEN** a matching saved row is disabled after startup
- **THEN** the gateway withdraws that tool and continues to expose the owner's other approved tools

### Requirement: Activate every approved GET in one local UTCP manual

The gateway SHALL activate the full approved set of parameterless GET tools for a selected JSON manual only when each operation belongs to the selected loopback socket. It SHALL preserve individual consent and the saved owner's local execution scope.

#### Scenario: An approved manual offers two distinct GET tools
- **WHEN** the current definitions match the saved approval
- **THEN** the gateway lists both tools and reports the active tool count to the owner
- **AND** approved dispatch reopens the manual and calls only the selected operation

#### Scenario: A sibling definition changes before dispatch
- **WHEN** revalidation finds a changed approval while the owner invokes a different sibling
- **THEN** the gateway withdraws every tool from the manual and reports that review is required
- **AND** the current invocation sends no operation request

#### Scenario: One approved operation declares a different socket
- **WHEN** the saved approval covers a tool on a different socket
- **THEN** the gateway withholds the full set and sends no request to that operation

### Requirement: Restore approved public UTCP manuals at startup

The gateway SHALL discover enabled, uniquely named, credential-free HTTPS manuals with a saved approval and an existing owner. Startup SHALL process eligible rows in saved order. Only matching and supported GET tools on the discovery origin SHALL become visible to their saved owner.

#### Scenario: An eligible saved manual follows a failed discovery
- **WHEN** an earlier eligible row fails and the next enabled row still matches its saved approval
- **THEN** the gateway records the first failure and makes the approved tools of the next row available to the matching owner
- **AND** disabled and ambiguous rows receive no discovery requests

#### Scenario: The public address set contains a nonpublic answer
- **WHEN** a configured public hostname resolves to a set containing a private or local address
- **THEN** the gateway withholds the tools without opening an HTTP connection

#### Scenario: The approved tool belongs to another origin
- **WHEN** one invocation URL has an origin different from the HTTPS manual
- **THEN** the gateway withholds the whole manual without calling the operation

#### Scenario: The owner approves one invocation
- **WHEN** the current configuration and fresh definitions still match the saved approval
- **THEN** the gateway sends only that operation through the same validated connection policy used for discovery
- **AND** another owner and an MCP client without settings access cannot dispatch it
- **AND** a later definition change withdraws the tool before another operation request

### Requirement: Discover public UTCP manuals before tool approval

Startup SHALL discover an eligible saved credential-free HTTPS manual without
an approval digest, using the existing owner and public destination checks. It
SHALL reserve separate bounded discovery capacity for such manuals while
processing eligible rows in saved order.

#### Scenario: An enabled manual has no saved approval digest
- **WHEN** its saved owner exists and discovery succeeds with supported tools
- **THEN** the owner sees that the definitions require review with a tool count of zero
- **AND** other accounts and requests without settings access cannot discover or call those tools

#### Scenario: The discovery capacity for unapproved rows is reached
- **WHEN** a matching approved row follows the full batch of unapproved rows
- **THEN** startup still checks the approved row and retains saved order for selected rows

### Requirement: Restore an approved vault-backed HTTPS manual at startup

For an enabled public HTTPS manual with the supported single-GET OpenAPI
shape, a valid saved approval and a saved API-key header mapping, startup
SHALL resolve the credential from the saved owner's vault without prompting.
It SHALL use the existing public destination checks and restrict authenticated
requests to the validated discovery origin.

#### Scenario: An approved manual is restored using its owner's key
- **WHEN** discovery succeeds over HTTPS and the definitions match the saved approval
- **THEN** the gateway registers the GET tool for the saved owner
- **AND** an individually approved call reloads the current key and definitions before dispatch
- **AND** a key echoed in the result is redacted

#### Scenario: Only another account has the mapped key
- **WHEN** the saved owner has no matching credential
- **THEN** startup reports a credential error without making a discovery request or prompting

#### Scenario: An OpenAPI operation points to another origin
- **WHEN** the discovery document defines an operation on a different origin
- **THEN** the gateway withholds the tool and sends no credential to that origin

#### Scenario: The composed gateway supports a subset of startup manuals
- **WHEN** a scoped binary test verifies a supported manual and startup remains incomplete
- **THEN** the inventory links the native composition point and leaves the interface open
- **AND** the partial implementation contributes no mapped test or green square

### Requirement: Discover public vault-backed UTCP manuals before approval

Startup SHALL discover an enabled public HTTPS manual that uses the supported
vault-backed single-GET template without a saved tool approval. It SHALL use
the saved owner's API key without prompting and the existing discovery budget
and public origin checks.

#### Scenario: Discovery succeeds before approval
- **WHEN** the saved owner has the mapped key and the definitions pass public HTTPS validation
- **THEN** the owner sees a connected manual that requires review and has zero registered tools
- **AND** discovery sends only the manual request and does not change the stored configuration

#### Scenario: An unapproved row is disabled or lacks its owner's key
- **WHEN** the manual is disabled or only another account has the mapped credential
- **THEN** startup sends no request for that manual, publishes no tool and never prompts

### Requirement: Activate a public OpenAPI GET with one query string

The configured public HTTPS startup service SHALL register a saved, approved
credential-free OpenAPI GET with one required string query parameter. It SHALL
publish the reviewed parameter schema and preserve individual call consent and
same-origin dispatch.

#### Scenario: An owner supplies the reviewed query
- **WHEN** the owner approves a call and current definitions still match
- **THEN** the gateway sends the declared value as one encoded query pair on the reviewed HTTPS endpoint
- **AND** input characters cannot change the path or supply another parameter

#### Scenario: The call has missing or extra inputs
- **WHEN** the call omits the string, supplies a non-string value or adds another parameter
- **THEN** the gateway withholds the request

#### Scenario: The definitions change before dispatch
- **WHEN** the approved parameter schema differs from fresh discovery
- **THEN** the gateway withholds the tool before sending the operation

### Requirement: Restore approved public OpenAPI manuals with multiple GETs

The configured public HTTPS startup service SHALL register all supported GET
operations in one approved credential-free OpenAPI manual of up to 1,000 tools.

#### Scenario: An approved manual contains two eligible GETs
- **WHEN** the saved owner starts the gateway with a matching approval digest
- **THEN** both tools are visible to the owner and each call requires individual consent
- **AND** reordering paths preserves approval and a call reaches only its reviewed operation

#### Scenario: An operation is unsupported or an operation ID repeats
- **WHEN** discovery reads a manual containing an unsupported operation or a duplicate operation ID
- **THEN** it rejects the entire manual

#### Scenario: A sibling definition changes before dispatch
- **WHEN** an individually approved call reloads a manual with a changed sibling definition
- **THEN** the gateway withdraws every tool from that manual before sending an operation

### Requirement: Restore TypeScript reference evidence for control access

The contract coverage ledger SHALL attach a successful, source-bound
TypeScript reference report for each of the six reviewed control-access
declarations.

#### Scenario: The exact control-access assertions pass
- **WHEN** the current TypeScript fixtures pass all six reviewed Rust assertion cases on stable inputs
- **THEN** the internal reference report records the six original Rust test IDs
- **AND** coverage checks the existing declaration fingerprints and accepts the corresponding report paths

#### Scenario: A case or current source evidence is missing
- **WHEN** a report omits a reviewed case, records a failure or does not match the reviewed inputs
- **THEN** the claim requires a matching reference run before its report path can be updated

### Requirement: Preserve approval when OpenAPI omits an empty parameter list

The bounded OpenAPI converter SHALL treat an omitted GET parameter list as
empty for a supported credential-free operation. It SHALL preserve the
canonical descriptor and approval digest used by the TypeScript client.

#### Scenario: An approved GET omits its parameters
- **WHEN** an eligible credential-free operation omits its parameter list at startup or revalidation
- **THEN** the gateway uses the same empty input schema and saved approval as for an explicit empty list
- **AND** invocation remains subject to individual consent and revalidation of the entire manual

#### Scenario: A parameter list is malformed or an approved header is missing
- **WHEN** an operation supplies an invalid parameter list or omits a required authentication header parameter
- **THEN** the bounded converter rejects the operation

### Requirement: Activate a public OpenAPI GET with an optional query string

A supported credential-free public HTTPS OpenAPI GET SHALL accept one optional
string query parameter under the same saved approval and dispatch policy as
the existing query input.

#### Scenario: An approved GET has an optional query parameter
- **WHEN** the parameter's required flag is false or omitted
- **THEN** discovery produces the same canonical descriptor and approval digest
- **AND** the owner can invoke the tool after individual consent
- **AND** an omitted input sends no query pair, while a supplied string including an empty string sends exactly one pair

#### Scenario: The caller provides invalid arguments
- **WHEN** the call supplies an undeclared name, a value that is not a string or a value beyond the URL limit
- **THEN** the gateway rejects dispatch before connecting to the manual or operation

#### Scenario: The parameter becomes required after approval
- **WHEN** the approved call reloads the document and the parameter is now required
- **THEN** the gateway withdraws the tool before dispatch and requires a new approval

### Requirement: Restore a vault-backed HTTPS JSON manual

Startup SHALL support a parameterless JSON UTCP GET on the same public HTTPS
origin as its saved manual. The gateway SHALL resolve the existing API-key
header mapping for the saved owner and bind the placeholder to the canonical
descriptor for review.

#### Scenario: An approved JSON manual is restored
- **WHEN** discovery succeeds with the saved owner's credential and the reviewed definition matches
- **THEN** the gateway registers the GET tool for that owner
- **AND** an individually approved call reopens the manual, reloads the current key and redacts any echoed value

#### Scenario: The JSON manual has no approved digest
- **WHEN** discovery succeeds for the saved owner before approval
- **THEN** the owner sees review required and no tool registers

#### Scenario: Discovery returns a different origin or an unsupported descriptor
- **WHEN** the document has an unsupported tool count, changes the origin or includes an unsupported template or input
- **THEN** the gateway withholds the tools before dispatch and does not send the credential to another origin

#### Scenario: An approved JSON definition changes
- **WHEN** the owner's approved call reloads a changed definition
- **THEN** the gateway withdraws the tool before dispatch and requires a new approval

### Requirement: Restore a saved custom API-key header

The gateway SHALL use the bounded API-key header name from the matching saved
auth templates for supported public HTTPS manuals. The reviewed descriptor
SHALL retain the placeholder and saved header spelling.

#### Scenario: An approved HTTPS GET uses a custom key header
- **WHEN** a saved JSON or OpenAPI manual requires an eligible custom header and discovery matches the approved definition
- **THEN** discovery and the individually approved call use that header with the current saved owner's credential
- **AND** the request stays on the reviewed origin and the result redacts any echoed credential

#### Scenario: The saved name is invalid or disagrees with the OpenAPI declaration
- **WHEN** the saved name is malformed or reserved, or the document declares a different header
- **THEN** the gateway exposes no tool and sends no operation request

#### Scenario: The default key header is used
- **WHEN** a saved manual uses the existing default header and matches its approval
- **THEN** the gateway restores the tool and uses that header for approved calls

### Requirement: Restore OpenAPI GETs authenticated by a security scheme

The gateway SHALL accept a supported vault-backed public HTTPS OpenAPI GET
with a matching security scheme and an empty or omitted operation parameter
list. It SHALL preserve the reviewed descriptor for each supported shape.

#### Scenario: An approved security-scheme-only GET is restored
- **WHEN** an approved OpenAPI GET omits its operation parameters and the security scheme matches the saved header
- **THEN** the gateway restores the tool for its owner
- **AND** an empty parameter list preserves approval for an individually authorized call on the same origin

#### Scenario: The operation adds the header as a required parameter
- **WHEN** an approved security-scheme-only definition gains an explicit required header parameter
- **THEN** the gateway detects the changed reviewed definition and withdraws the tool before dispatch

### Requirement: Restore a vault-backed OpenAPI GET with one query string

The gateway SHALL support one declared string query parameter on an approved
public HTTPS OpenAPI GET using the saved API-key security scheme.

#### Scenario: An approved query parameter is passed or omitted
- **WHEN** the owner individually approves a call with a value for its declared query input
- **THEN** the gateway sends exactly one encoded value on the reviewed origin with the saved header
- **AND** an omitted optional input leaves the query empty, while a required input must be supplied

#### Scenario: An undeclared credential input is attempted
- **WHEN** the caller supplies an undeclared credential argument
- **THEN** the gateway sends no operation request

#### Scenario: The query definition changes
- **WHEN** revalidation encounters a change to the required flag or another reviewed part of the query schema
- **THEN** the gateway withdraws the tool before dispatch and requires a new review

### Requirement: Restore grouped GETs in a vault-backed OpenAPI manual

The gateway SHALL restore all supported GETs in an approved public HTTPS
OpenAPI manual that matches the saved API-key security scheme and origin.

#### Scenario: An approved manual restores two GETs
- **WHEN** a saved approved manual contains two eligible GETs at the reviewed origin
- **THEN** the gateway exposes both tools to the saved owner
- **AND** individually approving one call dispatches only that GET using the saved header and its declared arguments

#### Scenario: A sibling definition changes
- **WHEN** revalidation encounters a changed definition for any tool in the approved manual
- **THEN** the gateway withdraws the whole group before dispatch and requires a new review

#### Scenario: The manual contains an unsupported operation
- **WHEN** an operation in the group fails the supported OpenAPI checks
- **THEN** the gateway withholds the whole group

### Requirement: Restore grouped GETs in a vault-backed JSON manual

The gateway SHALL restore all supported parameterless GETs in an approved
vault-backed public HTTPS JSON manual when every operation matches its saved
origin.

#### Scenario: An approved JSON manual restores two GETs
- **WHEN** a saved approved JSON manual contains two eligible GETs at the reviewed origin
- **THEN** the gateway exposes both tools to the saved owner
- **AND** an individual approval dispatches only the requested tool with the saved header

#### Scenario: A sibling definition changes
- **WHEN** revalidation encounters a changed definition for any tool in the approved JSON manual
- **THEN** the gateway withdraws the whole group before dispatch and requires a new review

#### Scenario: A sibling operation is invalid or points outside the approved origin
- **WHEN** any descriptor in the group fails the operation or origin checks
- **THEN** the gateway withholds the whole group before dispatch

### Requirement: Review more saved public UTCP manuals at startup

The gateway SHALL attempt up to sixteen eligible saved public HTTPS manuals
with approval and independently up to sixteen without approval. It SHALL
process these attempts sequentially in saved order and apply the existing
owner, destination, approval and cancellation checks to every attempt.
Explicit local review and activation SHALL allow at most eight selectors.

#### Scenario: Either public startup category reaches sixteen attempts
- **WHEN** more than sixteen eligible rows in each category are present with a disabled sibling
- **THEN** the gateway checks the first sixteen eligible rows of each category in saved order
- **AND** the overflow and disabled rows stay disconnected and send no requests
- **AND** the saved owner can see tools only for approved rows with matching definitions
- **AND** checked rows without approval show that review is required and expose no tools

### Requirement: Restore a vault-backed HTTPS API key with a Bearer prefix

For supported public HTTPS JSON and OpenAPI GETs, the gateway SHALL accept
matching saved API-key header declarations with the literal Bearer prefix
followed by the JAIT_API_KEY placeholder. It SHALL retain the full saved
placeholder in the canonical descriptor, resolve the saved owner's current
key and prepend the prefix only when constructing the sensitive header.

#### Scenario: An approved tool uses a prefixed API key
- **WHEN** discovery returns eligible definitions matching the saved approval
- **THEN** the gateway exposes the approved tool to its saved owner
- **AND** an individually approved call uses the current prefixed key for discovery and the operation on the reviewed origin
- **AND** the response redacts any echoed key

#### Scenario: A saved prefix or destination is outside the supported shape
- **WHEN** the authentication declarations differ, the prefix is unsupported or the prefixed request would use local HTTP
- **THEN** startup does not dispatch the request

#### Scenario: The registered operation points outside the approved origin
- **WHEN** a discovered operation points outside the saved public HTTPS origin
- **THEN** the gateway withholds the tool before operation dispatch

### Requirement: Verify configured UTCP connections through the Rust binary

The inventory SHALL reference an enabled Rust integration test for the
configured UTCP connection service after verifying native startup through the
gateway executable.

#### Scenario: An explicit local startup batch contains different approval states
- **WHEN** a gateway starts with an approved saved manual, a manual with changed definitions, and a disabled sibling selected for local activation
- **THEN** the gateway checks the enabled manuals in saved order and leaves the disabled sibling disconnected without requesting it
- **AND** only the saved owner can see the approved tool and the changed manual requires a new review
- **AND** the saved configuration remains intact

### Requirement: Verify private events without interfering with the managed gateway
The verification runner SHALL execute the unchanged compiled gateway and tests with one server slot per isolated network namespace.
#### Scenario: The host gateway owns its slot
- **WHEN** the two private socket cases, terminal approval and saved manual startup are checked
- **THEN** each named test must pass exactly once in an offline fixture with no access to the host service or user state
- **AND** a missing, skipped or failed test fails verification without changing the inventory or granting broadcast credit
