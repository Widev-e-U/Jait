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
