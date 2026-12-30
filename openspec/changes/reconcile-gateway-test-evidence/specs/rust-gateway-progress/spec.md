## ADDED Requirements

### Requirement: Distinguish public and private mappings
The matrix SHALL report tests for both public contracts and private exclusions while disclosing separate counts for each.

#### Scenario: An internal event has an exclusion test
- **WHEN** a private candidate has governed binary evidence that the event stays off the socket
- **THEN** count the entry once as a tested exclusion, retain the original inventory status and give it no public broadcast or improvement credit

#### Scenario: Evidence disappears
- **WHEN** a mapping loses the required test or contains conflicting evidence
- **THEN** report an open entry or fail validation

### Requirement: Credit reviewed native behavior
The ledger SHALL bind verified source reviews to the current reference and focused native contract evidence.

#### Scenario: A reference changes
- **WHEN** TypeScript skill selection or other reviewed behavior changes
- **THEN** withhold credit until the changes have been reviewed and the native behavior tested

#### Scenario: Evidence is incomplete
- **WHEN** a source still has unresolved implementation or verification gaps
- **THEN** keep it visible in the denominator without granting verified credit

### Requirement: Preserve source contracts at changed boundaries
The Rust implementation SHALL preserve the reviewed TypeScript behavior for skills, provider inputs, notification data and microphone configuration.

#### Scenario: An override claims the same bundled skill path
- **WHEN** a plugin submits a core identity even with the original path
- **THEN** keep the bundled skill and allow a legitimate bundled refresh

#### Scenario: A provider requests an operation
- **WHEN** provider input contains a task list fallback, quoted mail or an unsafe token count
- **THEN** match the reference task and mail normalization and reject unsafe compaction counts

#### Scenario: A notification identifies an agent
- **WHEN** an authorized attention request carries optional agent identity
- **THEN** retain that identity through delivery and listing without carrying it into a replacement that omits it

#### Scenario: A realtime microphone has no configured hint
- **WHEN** no nonempty recognition hint was configured
- **THEN** omit the realtime transcription prompt and retain independent ordinary dictation defaults

#### Scenario: An empty API key is configured
- **WHEN** no provider is selected and the OpenAI API key is empty
- **THEN** use the same local provider fallback as TypeScript

#### Scenario: An allowed worker has both bundled instructions and on-demand skills
- **WHEN** the worker selects enabled skills inside its owner, thread and profile scope
- **THEN** read only core instructions from the trusted bundled directory, and offer discovery for other selected skills without reading their content
- **AND** keep explicit empty lists, disabled skills and untrusted core identities excluded

### Requirement: Compare native and reference boundaries
Tests SHALL exercise the current source behavior with the same inputs on both sides when behavior depends on JavaScript string or number handling.

#### Scenario: An address is ambiguous
- **WHEN** a transcript includes a single letter after a greeting, a spelled name, a combining mark or a similar word
- **THEN** normalize using the reference whitespace and word boundaries and require a configured positive decision before activating an ambiguous address

#### Scenario: A provider reports a busy session
- **WHEN** the busy message names active compaction
- **THEN** apply the compaction retry policy with the reference limit and notice
- **AND** leave generic busy sessions, expired quotas and billing failures ineligible for automatic replay

#### Scenario: A subscription reaches its allowance
- **WHEN** the provider reports a monthly percentage at or above the warning threshold
- **THEN** preserve warning and rejection status, cap utilization at one, and mark overage only above the allowance when pay-as-you-go is enabled

#### Scenario: A provider launches a subprocess
- **WHEN** platform, configuration and available executables select direct execution or a managed scope
- **THEN** preserve command arguments and compare scope naming and resource settings without starting a real user session

#### Scenario: An evidence item cannot be retained
- **WHEN** a projected result exceeds the item limit in UTF-16 code units or the store cannot be written
- **THEN** return the matching recovery guidance, omit the reference and preserve authorization checks and explicit read pages

### Requirement: Preserve provider key usage and selection behavior
Rust SHALL honor the reference provider usage contract and filter automatic selection before ranking or reusing a conversation choice.

#### Scenario: An owner refreshes an OpenRouter profile
- **WHEN** an owner explicitly refreshes a configured profile
- **THEN** use the fixed HTTPS key usage endpoint, deny redirects, respect a two-second deadline and return only the finite usage and finite or null remaining limit
- **AND** keep missing, malformed, expired, administrative and rate-limited key results unavailable without exposing credentials

#### Scenario: Cached or scoped usage is requested
- **WHEN** the owner asks for cached profiles or a single connection
- **THEN** perform no network request for a cached read and refresh only the matching profile on a scoped request

#### Scenario: Automatic selection considers OpenRouter
- **WHEN** the reference would exclude a paid route, an unavailable key or an exhausted allowance
- **THEN** exclude it before selection, retain eligible alternatives, and prefer profiles with known quota headroom

### Requirement: Honor provider context on a reused session
The native session owner SHALL run compaction before the next request only when the same provider session reports both pressure and a supported native command.

#### Scenario: An advertised operation succeeds
- **WHEN** a reused session reports safe token counts above the threshold and advertises compact or compress
- **THEN** invoke the preferred advertised command through the existing transport before the user prompt, drain updates, preserve measured prompt usage and wait for new occupancy before another attempt

#### Scenario: The provider rejects the command
- **WHEN** a command fails and the provider has settled it without a quota denial or interruption
- **THEN** continue the user request once and apply the existing failure backoff on the same session

#### Scenario: Context or ownership is uncertain
- **WHEN** the session changes, a command is absent or counters are unsafe
- **THEN** do not dispatch a context operation

#### Scenario: The auxiliary request is still in flight
- **WHEN** cancellation, an unresolved timeout or a terminal quota error prevents safe continuation
- **THEN** stop the turn, prevent replay and preserve session authorization boundaries

### Requirement: Preserve guarded plan task transitions
The Rust gateway SHALL follow the reference state graph, run status precedence and dependency rules when dispatching and settling plan tasks.

#### Scenario: An attempt returns a successful report
- **WHEN** the worker has finished its verification and still owns the active attempt
- **THEN** record the verifying transition before recording success in the same transaction
- **AND** reject a stale attempt without publishing a result or unlocking a dependent task

#### Scenario: A prerequisite changes state
- **WHEN** a prerequisite has failed, been cancelled, passed or is awaiting resolution
- **THEN** update pending and blocked tasks in dependency order and preserve active, completed and interrupted tasks
- **AND** give active tasks priority over interrupted tasks and unfinished tasks priority over terminal results when deriving the run status

#### Scenario: Several tasks compete for workers
- **WHEN** eligible tasks are ready in the same run
- **THEN** choose by priority and definition order within the available capacity, excluding live tasks and conflicting resources
- **AND** retain the existing checks for ownership, live worker authority, halt, quotas and completed dependencies

### Requirement: Preserve MCP name bindings
The Rust gateway SHALL list only names that dispatch to the same registered tool in the current caller's permitted catalog.

#### Scenario: An alias has a direct binding
- **WHEN** a provider spelling maps to both a dotted tool and a tool containing a literal underscore
- **THEN** prefer the dotted tool for provider calls and preserve exact dotted requests containing literal underscores
- **AND** disabling the preferred tool cannot transfer its advertised spelling to another tool

#### Scenario: A provider spelling has no unique binding
- **WHEN** two permitted tools encode to the same name and neither has a direct binding
- **THEN** omit that name from the list, reject ambiguous calls and keep exact names usable subject to the existing policy
- **AND** do not expose tools outside the caller's scope or supply disabled tools to nested code

### Requirement: Preserve canonical project boundaries
The strict path helper SHALL validate existing ancestors under an already canonical project root before terminal chat filesystem operations.

#### Scenario: An existing path is read
- **WHEN** a caller supplies a denied path, a symbolic link or a moved root
- **THEN** refuse access even for a link pointing back into the same project and retain the existing handle-based scope checks

#### Scenario: A path is being created
- **WHEN** the operation permits a missing suffix
- **THEN** verify every existing component and the last existing ancestor without creating a file during validation
- **AND** keep ordinary reads of missing files unsuccessful

### Requirement: Preserve loop measurement ownership and lifecycle
A native tracker SHALL observe only the running session's current local project without advancing the loop revision.

#### Scenario: Measurement contents change or become unreadable
- **WHEN** a selected source becomes readable, changes, fails and recovers
- **THEN** match the reference values and status transitions and send an owner update only when the status or measurement changes

#### Scenario: A file is replaced or the goal is no longer active
- **WHEN** a file is replaced atomically or the session is paused, moved, stopped or monitored after a restart
- **THEN** recognize a replacement, stop inactive subscriptions, and reject measurements outside the current local project

### Requirement: Preserve the internal chat listener and token
The gateway SHALL supply the same reachable address family, port and scoped bearer authorization as the reference for local provider tools.

#### Scenario: An internal dispatch starts a local provider
- **WHEN** the listener uses a wildcard or a concrete IPv4 or IPv6 address
- **THEN** use the corresponding loopback for a wildcard and retain explicit addresses, brackets and port
- **AND** keep authorization bound to the active owner and session and revoke it on release

### Requirement: Preserve scoped settings proofs
Settings proofs SHALL remain bound to the authenticated user, session, project and trusted runtime mode and SHALL never replace authorization.

#### Scenario: An active provider changes mode or resumes with a restricted scope
- **WHEN** a signed provider turn changes runtime mode or becomes a question, ask-only or handoff turn
- **THEN** reject the old proof for the new mode and deny settings on restricted turns
- **AND** keep deferred-only, owner, session and consent checks in force

#### Scenario: A test compares the native and reference signatures
- **WHEN** the same synthetic user, session, project and mode are supplied to each implementation
- **THEN** confirm interoperability for supervised and full-access proofs and reject missing, repeated and mismatched proofs

### Requirement: Preserve private terminal state
The native node command SHALL read only trusted saved settings and replace them atomically.

#### Scenario: Settings are missing, malformed, oversized or accessible by another user
- **WHEN** a caller opens a saved node connection
- **THEN** return no saved settings when absent and never use unsafe or malformed data to select an endpoint
- **AND** accept a private file up to 16 KiB and reject a write that would make it unreadable

#### Scenario: Replacement succeeds or fails
- **WHEN** a private write replaces the previous connection or cannot rename its temporary file
- **THEN** publish only complete private contents and leave no temporary files after a failed rename

### Requirement: Recognize sensitive tool inputs consistently
The gateway SHALL mask credentials in audit copies without modifying execution inputs and reject unsafe literal credentials in stored templates.

#### Scenario: Nested values include headers and identifier keys
- **WHEN** the registry handles nested objects, arrays, camel case, separators and deeply nested inputs
- **THEN** match the reference's secret and header rules, keep permitted identifiers and mask values beyond the nesting limit
- **AND** continue to protect compact proxy authorization keys in audit and template checks

### Requirement: Preserve messenger adapter packaging
The native packager SHALL execute the reference adapter build without bundling the native SDK binding.

#### Scenario: A real adapter is bundled
- **WHEN** the builder override is empty or explicitly supplied
- **THEN** use the expected executable and produce the same bundle as the reference for the same local sources
- **AND** preserve failure status without attempting to load the SDK or reach an external service

### Requirement: Check an agent GitHub App without returning credentials
The authenticated GitHub tools SHALL support verification and connection testing on the selected owner's agent, respecting the existing consent and credential boundaries.

#### Scenario: An agent or operator requests verification
- **WHEN** a caller selects verify by agent id or from an owned thread
- **THEN** resolve the agent exactly as for status and return public connection metadata or a verification error
- **AND** keep the legacy tool limited to connection testing without exposing an installation token, a private key or an execution environment

#### Scenario: A saved installation is missing or stale
- **WHEN** the App matches and an installation is absent or its lookup returns 404
- **THEN** attach only a single active installation for that App and invalidate cached credentials before further use
- **AND** keep ambiguous, suspended or mismatched installations unavailable

#### Scenario: A connection changes during verification
- **WHEN** a different operation changes the persisted connection while an effect is pending
- **THEN** discard that response without restoring or using stale credentials

#### Scenario: The caller tests a connection that needs verification
- **WHEN** the connection is incomplete or was previously rejected
- **THEN** check the live App and installation before testing repository access and respect the authorized user and agent throughout

### Requirement: Limit catalog results to the requesting user
The catalog SHALL expose a UTCP tool only to a matching authenticated owner.

#### Scenario: An overbroad registry returns multiple owners
- **WHEN** an ordinary or MCP call requests a tool name, page, schema or search
- **THEN** exclude foreign, malformed and unowned entries before matching, counting or ranking

### Requirement: Preserve terminal destination intent
A terminal request SHALL never execute on a device solely because an inherited project selection overrides an explicit SSH field.

#### Scenario: A call supplies multiple destinations
- **WHEN** an explicit nonempty execution node and any SSH field occur together
- **THEN** reject the combination without forwarding anything to a device or a local shell
- **AND** keep project move destination handling independent from tool execution

#### Scenario: SSH is the only explicit destination
- **WHEN** the current project is paired with another device
- **THEN** clear the inherited node and retain the SSH arguments, execution options and caller consent boundary at the gateway
- **AND** refuse unsupported SSH execution without silently falling back to an ordinary terminal

### Requirement: Preserve pull request presentation and scoped operations
The Rust pull request service SHALL preserve the reference's response shape and keep operations restricted to the approved account, repository and revision.

#### Scenario: An upstream response includes sparse or mixed data
- **WHEN** a pull request contains missing optional metadata or nested actors, checks, reviews, commits and files
- **THEN** match TypeScript's public JSON including nullable fields, filtered rows, string trimming, truthiness and numeric conversion
- **AND** keep invalid pull request identities and oversized responses blocked before presentation

#### Scenario: The caller requests a write or conflict resolution
- **WHEN** the action lacks authority or the reviewed revisions have changed
- **THEN** do not issue an unapproved write or retry an uncertain operation
- **AND** keep binary and deleted conflict sides separate from text

### Requirement: Validate workflow worker identity and output
Rust SHALL keep the worker selected for a task bound to its authenticated owner and reject reports outside the issued attempt.

#### Scenario: An agent changes before dispatch
- **WHEN** a saved agent is unavailable, newly paused, edited or configured for an unauthorized provider
- **THEN** refuse the stale selection without substituting a worker
- **AND** keep check-only tasks separate from agent dispatch

#### Scenario: A worker returns a task report
- **WHEN** the worker supplies a structured result
- **THEN** validate object shape, identity, status, error, paths and field bounds before projecting it
- **AND** redact credential-like data, reject invalid control fields and enforce the task's write scope
- **AND** keep the verification decision with the gateway

### Requirement: Keep scripted tool lookup within the granted catalog
The Rust gateway SHALL resolve a unique encoded MCP name to the same eligible tool as its canonical spelling without extending any grant.

#### Scenario: An MCP script uses an encoded name
- **WHEN** a single registered name encodes to the requested alias and the current session can use it
- **THEN** validate the call and dispatch it under its canonical name with the original session authority

#### Scenario: A disabled or hidden tool shares a name
- **WHEN** a script requests an ambiguous alias or an unavailable exact name
- **THEN** reject the request without revealing hidden candidates or calling another tool
- **AND** keep explicit authorized canonical names available and keep script-only and direct-only calls separate

### Requirement: Run contract fixtures in the isolated verification environment
Offline gateway tests SHALL exercise the same ownership, caller identity, payload, retry, and cleanup expectations inside the project’s read-only test image.

#### Scenario: An offline fixture needs a local dependency
- **WHEN** a scoped binary test uses a mock provider, simulated container lifecycle, or local TypeScript reference
- **THEN** use the isolated image’s existing runtime and verified read-only fixture inputs
- **AND** keep the project’s process, network and source verification safeguards

#### Scenario: Steering is persisted after a retry
- **WHEN** a turn receives a queued update before retrying
- **THEN** retain its original receipt and visible content in order without replaying duplicate updates

### Requirement: Account-scoped usage and owner delivery
The Rust gateway SHALL keep journal fallback within an authorized account and publish owner notifications with their original persisted identity.

#### Scenario: An active provider reuses a journal
- **WHEN** a provider turn appends records to the current or a linked child journal in the default or configured account directory
- **THEN** only newly completed calls contribute once across turns, protocol counters take precedence, and unlinked or unsafe paths contribute nothing

#### Scenario: An agent retries delivery
- **WHEN** a saved agent repeats a thread completion after the notification has been read
- **THEN** the committed message and receipt survive without a second publication, and a disallowed or foreign agent cannot reuse the delivery

#### Scenario: First request after startup
- **WHEN** authentication and preview operations are used concurrently before other services initialize
- **THEN** supported token operations work with the same validity and scope checks as normal operation

### Requirement: Shared gateway wire shapes
The gateway SHALL preserve optional provider login and orchestration data when the same shapes are supplied through supported native routes.

#### Scenario: An asynchronous login finishes
- **WHEN** a provider returns a terminal identifier or its status reports a completed or failed login
- **THEN** the login response retains the terminal identifier when present and the owner receives the existing change signal without private sign-in output

#### Scenario: A client saves plan task options
- **WHEN** a plan task includes dependencies, resources, worker selection, verification gates, tools, retry, priority or timeout options
- **THEN** the stored task and typed wire representation preserve those fields and the normal admission checks still govern execution

### Requirement: Delegated Vibe login outcomes
The Rust gateway SHALL return browser sign-in details only for an explicitly requested sign-in through a supported account provider and SHALL scope the outcome to the current attempt.

#### Scenario: An account agent offers a delegated browser flow
- **WHEN** the current login advertises a fresh HTTPS URL without embedded credentials and a private attempt identifier
- **THEN** the gateway returns the URL and optional user code, completes on that same agent within the bounded window, and reports only a successful status or a fixed failure message

#### Scenario: A login becomes invalid
- **WHEN** a provider omits the required capability, supplies unsafe details, disconnects, times out or is superseded
- **THEN** an unsuccessful or obsolete attempt never authenticates the account and late responses cannot overwrite the next attempt

### Requirement: Respect the owner's meeting settings and provider
The Rust gateway SHALL preserve optional meeting settings, protect saved secrets and run questions and summaries with the current owner's provider when no dedicated local model endpoint was selected.

#### Scenario: An owner updates just the speech endpoint
- **WHEN** a current client saves a valid Parakeet URL without Nemotron settings
- **THEN** speech setup is complete, the response names the owner's chat provider, omitted settings survive, and only the speech service is probed
- **AND** a configured legacy local model remains pinned and saved secrets stay private

#### Scenario: A worker summarizes or answers a question
- **WHEN** an authorized recording uses the owner's chat provider
- **THEN** resolve a valid user-scoped selection once per operation, pass transcript content only as data and require complete nonempty text within the deadline
- **AND** refuse unavailable, disabled, reassigned or unsupported providers, tool attempts and incomplete responses without falling back to another account

### Requirement: Match the scheduling workspace double
The Rust test suite SHALL exercise the inert workspace interface using the published helper behavior without exposing the double to real workers.

#### Scenario: A task with no workspace changes is retried
- **WHEN** scheduling tests ask the inert provider to prepare, inspect and integrate repeated independent attempts
- **THEN** every result uses the fixed placeholder path and clean scope and no attempt merges any work

### Requirement: Preserve account integration patch results
The native settings tools SHALL use owner-scoped stores, preserve the order of changed fields in the response and keep credentials confined to the private prompt and the corresponding store.

#### Scenario: An approved channel patch contains several keys
- **WHEN** supported settings arrive in a different order than their sorted storage keys
- **THEN** return the changed names in request order and append the token field only if its value was explicitly changed
- **AND** keep credential values out of the response, context and public snapshot

#### Scenario: A stored vault token has no usable endpoint
- **WHEN** the owner clears a saved token whose endpoint is absent or no longer valid
- **THEN** permit clearing and continue rejecting changes that redirect the credential

#### Scenario: A chat moves between devices
- **WHEN** a provider is missing, owned by a different user, unavailable or pinned to another location
- **THEN** enforce current account access, the target device capability and the existing model reconciliation rules

### Requirement: Private account integration history

After a successful approved channel or email change, the Rust gateway SHALL return the live destination and a session-bound link to its change summary. The summary SHALL contain field names without supplied values, inputs or outputs.

#### Scenario: An owner updates a credential
- **WHEN** the owner approves a channel credential change and enters the value privately
- **THEN** only the public field names are recorded, and a different session cannot retrieve that summary

#### Scenario: A write rolls back
- **WHEN** the audit write fails or the action is cancelled before commit
- **THEN** the gateway commits neither the settings change nor a history entry

### Requirement: Private responsibility access and recovery

The gateway SHALL check current owner, agent, room, source and model access during subscription admission and private work. It SHALL preserve the reference outcome bounds, event deduplication, checkpoint versions and daily budget, keep retention bounded and reject incomplete provider replies. It SHALL keep turns tool-free and cancel or discard results after access is revoked.

#### Scenario: An inaccessible Messenger room
- **WHEN** a caller previews or creates a responsibility for a room with no active owned session or no assistant access
- **THEN** the gateway rejects the rule without creating work or reading private messages

#### Scenario: A stale or inconsistent snapshot
- **WHEN** a connector returns conflicting items, incomplete pages, or data for a revoked source
- **THEN** the runner does not publish that evidence or advance a cursor with those items

#### Scenario: A malformed checkpoint
- **WHEN** the provider returns partial text, a null wait interval, a disallowed handoff or a value outside the reference bounds
- **THEN** no result or partial handoff is committed and only a generic failure is recorded

#### Scenario: Parallel private work
- **WHEN** several authorized agents have pending responsibilities
- **THEN** no more than four turns run concurrently, each agent has at most one running claim, and cancellation prevents late checkpoint writes

#### Scenario: Expired events
- **WHEN** hourly retention runs
- **THEN** it limits deletion to old events without outstanding work and old usage days

### Requirement: Bound remote turn waits

The remote provider SHALL apply independent completion and transport deadlines and release abandoned waiters.

#### Scenario: An accepted turn receives no completion
- **WHEN** a completion has been missing for thirty minutes
- **THEN** the gateway emits a single session error and keeps the session available for retry

#### Scenario: A transport call is still pending
- **WHEN** completion times out before a transport response arrives
- **THEN** the transport retains its thirty-minute and thirty-second deadline and dropping the turn releases its waiter without another timeout

#### Scenario: A turn finishes early
- **WHEN** a terminal event, synchronous result, cancellation or failure ends a turn
- **THEN** a late timer cannot publish a second result

### Requirement: Compare current gateway contracts with isolated inputs

The review SHALL compare the same synthetic inputs across implementations while preserving operational limits, permissions and session scope.

#### Scenario: Reference history exceeds the driver limit
- **WHEN** the combined history cases exceed the allowed input size
- **THEN** compare bounded groups in order and preserve the original large values and threshold checks

#### Scenario: Host configuration differs
- **WHEN** tests exercise environment presence, provider limits or filesystem notification delivery
- **THEN** use deterministic fixtures and assert the platform-specific fallback interval without disabling event-driven reconciliation

#### Scenario: A user asks for tools or current work
- **WHEN** a scoped registry is searched, a queue item is claimed, or a progress entry is revised
- **THEN** preserve ownership, tool names, transport metadata and the reference update semantics across restarts

### Requirement: Match execution checkpoint evidence

The native guard SHALL use the same command output, exit code precedence, failure groups, coordination results and provider telemetry classification as the reference guard.

#### Scenario: An apparently successful command reported an error
- **WHEN** a result has an empty output field and reports a command failure in stderr or a nonzero numeric exit_code
- **THEN** the guard records the failure and applies the same retry limit across terminal aliases

#### Scenario: Recovery and new evidence
- **WHEN** the same tool recovers, an independent tool repeats an error, or a coordination tool returns a read or a write
- **THEN** only the recovered tool clears its own retries and only distinct successful observations or changes advance progress

#### Scenario: Internal status events
- **WHEN** a provider reports a Guardian assessment or a context compaction
- **THEN** the event classifier distinguishes that telemetry from ordinary tool calls including context reads

### Requirement: Preserve exact transcript, terminal and repair boundaries

The gateway SHALL match the observable voice and shell boundaries of the reference and upgrade older databases with missing columns without losing the current views.

#### Scenario: Mixed alphabet and uppercase spellings
- **WHEN** a recognized spelling contains an umlaut or is preceded by a long s
- **THEN** the gateway uses the reference word boundaries and capitalization for each substitution

#### Scenario: A Windows path appears in Fish output
- **WHEN** a line such as C:\work> occurs outside Command Prompt
- **THEN** Fish retains it and the gateway continues to recognize shell-specific prompts

#### Scenario: Required columns predate their dependent view
- **WHEN** a database from before migration 100 lacks both reasoning_effort and disabled_tools
- **THEN** repair both exactly once and verify that the final agent_authorized_work view is queryable after the upgrade

### Requirement: Compare generated plans with the reference

The gateway SHALL reproduce the current built-in templates, validate substituted parameters and keep generated tasks in proposed state.

#### Scenario: An owner selects a template
- **WHEN** a caller supplies valid parameters, including defaults, whitespace and literal placeholder syntax
- **THEN** every generated field and proposed status matches TypeScript

#### Scenario: Invalid fields after substitution
- **WHEN** a caller supplies an unknown template, a missing value, a long string, a conflicting resource or an unsafe path
- **THEN** the gateway returns the reference issue list and message without starting a worker

### Requirement: Reproduce local Matrix setup effects without external services

The optional native setup command SHALL preserve the reference command arguments, configuration fields, credential prompt boundary, project scope and loopback binding.

#### Scenario: An owner initializes and starts a server
- **WHEN** the local runtime returns a pinned image and reports no container
- **THEN** the command creates a private configuration and proposes the same loopback-only server arguments

#### Scenario: A previously configured server receives a control command
- **WHEN** an owner asks for status, logs, restart, shutdown, user registration or bridge registration
- **THEN** the command uses the selected project and returns the matching status and messages while keeping registration contents private

#### Scenario: A package builder is configured
- **WHEN** the Messenger adapter is bundled with a default, explicit, empty or failing build program
- **THEN** the native and JavaScript adapters agree on the output bytes, external binding and failure code

### Requirement: Return a normalized Teams bridge status

The gateway SHALL project only supported status, account and tenant fields from a bounded Teams probe and generate the platform and timestamp itself.

#### Scenario: An account lists several tenants
- **WHEN** a result mixes expired, disconnected, legacy, malformed and repeated tenants
- **THEN** the gateway uses the reference account naming, email rules, tenant limits, deduplication and connected flags

#### Scenario: Unexpected host output
- **WHEN** a host includes other fields, a fabricated timestamp, a reauthentication command or malformed JSON
- **THEN** no unreviewed host fields or commands reach the client and a malformed result yields a bounded error state

#### Scenario: A cached status is refreshed
- **WHEN** an authenticated client fetches status and requests an explicit refresh
- **THEN** the refresh reads the fixture again without making any other account changes

#### Scenario: An offline shell asset build checks its gateway package
- **WHEN** a checkout uses the native adapter for an explicit source package or its own sibling package
- **THEN** the generated module and missing, current and stale check results SHALL match the Node generator
- **AND** check mode SHALL leave both packages untouched and reject a relative override

### Requirement: Preserve Unicode settings and exercise protected local fixtures
The gateway SHALL enforce the reference meeting string limits and SHALL retain directory identity and certificate checks during local verification.

#### Scenario: An owner saves supplementary characters
- **WHEN** a label or vault contains 80 or 500 Unicode code points respectively, or exceeds its limit by one
- **THEN** the gateway agrees with TypeScript at and beyond both limits, while the independent endpoint length check remains in effect

#### Scenario: Deletion is cancelled during provider disposal
- **WHEN** the owner retries a cancelled deletion in a private local account directory
- **THEN** the operation completes without adopting a replacement directory or changing another user's settings

#### Scenario: OpenSSL defaults to creating a certificate authority
- **WHEN** the local HTTPS fixture generates its own server certificate
- **THEN** a validating TLS client can use the certificate for the loopback server and observe the same response changes as the HTTP fixture
