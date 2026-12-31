## ADDED Requirements

### Requirement: Stable native tool definitions
The gateway SHALL preserve public tool names, keys, aliases, metadata, native module mappings, registration gates and order when sharing definitions.

#### Scenario: Enumerate and resolve tools
- **WHEN** a caller enumerates the tool names and looks up each name
- **THEN** the original variants and keys round trip in the same order and unknown names remain unknown

#### Scenario: Resolve an ordered plan
- **WHEN** the registry receives a set of service dependencies
- **THEN** it returns only the factories whose gates are satisfied in their original order, independent of export order

### Requirement: Consistent tool boundaries
The gateway SHALL retain adapter-specific validation, coercion, permission, error and result contracts and stop cancelled work before dispatch.

#### Scenario: A signal is cancelled
- **WHEN** an adapter receives a true aborted flag at the top level or on the signal, even if the other flag is false
- **THEN** it returns its cancellation result without starting a host operation

#### Scenario: Validation fails
- **WHEN** the input is invalid or the validator raises an exception
- **THEN** the tool returns a failure without a host operation or panic

#### Scenario: A browser operation is denied
- **WHEN** policy denies an operation or a secret-safe capture would expose content
- **THEN** the protected action remains blocked with the existing response

#### Scenario: Supplied browser policy is malformed
- **WHEN** an explicit permission object, deny list or tool policy cannot be decoded
- **THEN** the browser adapter refuses the request without dispatch or exposing the malformed policy

#### Scenario: Explicit denial applies across recognized browser aliases
- **WHEN** the current name or an older name of a browser operation is denied
- **THEN** the driver receives no call through any recognized spelling, even with a consent grant

#### Scenario: A valid browser policy permits an approved call
- **WHEN** a valid session approval or explicit grant meets the configured consent requirement
- **THEN** the allowed request reaches the driver exactly once

### Requirement: Authorized Git request reuse
The gateway SHALL use the bounded, approved Git request for dispatch and keep owner, path and command restrictions effective through execution.

#### Scenario: A local Git operation runs
- **WHEN** authorization succeeds and the same user is still authenticated
- **THEN** the handler receives the approved fields and runs within the existing command and cancellation scope

#### Scenario: Authority is unavailable or identity changes
- **WHEN** the approved request is missing, denied or belongs to another user
- **THEN** no local Git command runs

#### Scenario: An approved project has commits
- **WHEN** the pull request summary is generated for a valid local range
- **THEN** it includes the commit subjects and diff statistics using existing permissions, and an unavailable range still returns the summary and footer

### Requirement: Consistent plan checkout admission
The gateway SHALL apply the same project boundary and concurrency checks to status, review, apply and cleanup while retaining operation-specific checks.

#### Scenario: Invalid checkout
- **WHEN** a run identifier or checkout falls outside the accepted bounds
- **THEN** the operation fails before accessing Git or mutating a worktree

#### Scenario: Operation completes or fails
- **WHEN** a plan checkout operation ends
- **THEN** the admission slot is released and other eligible operations can proceed

#### Scenario: Review rechecks its checkout
- **WHEN** review reads branch references after inspecting status
- **THEN** it requires the exact project checkout and an ordinary local Git directory again

#### Scenario: Cancellation before an effect
- **WHEN** cancellation is observed before merging or removing an empty workflow directory
- **THEN** the gateway skips the effect and returns a conflict

### Requirement: Team delivery recovery
The gateway SHALL use the live assignment and goal when recovering an interrupted goal follow-up. It SHALL preserve the rights and status checks for claims, steering, terminal review and saved checkpoints.

#### Scenario: An interrupted follow-up is obsolete
- **WHEN** a running follow-up is awaiting startup recovery and its goal is changed, removed or closed
- **THEN** the gateway withdraws that retry and leaves the work interrupted for manual review

#### Scenario: Recovery remains valid
- **WHEN** an interrupted follow-up still has its assignment and the same active goal
- **THEN** it remains eligible for normal recovery even if its own work changed milestone progress

#### Scenario: Ordinary recovery
- **WHEN** running and interrupted threads have prior recovery records
- **THEN** each eligible thread is queued once, running threads come first and missing provider handles do not erase saved ones

#### Scenario: A late result or a guard block
- **WHEN** a delivery is stopped, already settled, or blocked by a saved execution guard
- **THEN** stopped or settled work publishes no further result and only a verified guard block uses the special blocked reply

### Requirement: Consistent thread stops
The gateway SHALL apply the same owner and binding checks to tool and HTTP stops and preserve each caller's public response.

#### Scenario: An old provider replies after replacement
- **WHEN** a provider stop or failure arrives for a thread that has changed sessions
- **THEN** cleanup leaves the replacement session's queued guidance intact

#### Scenario: An interrupt races with completion
- **WHEN** the local turn finishes normally before cancellation drains
- **THEN** the gateway keeps the completed state and does not announce a later interruption

#### Scenario: An authorized stop completes
- **WHEN** an owner or tool stops the correct thread
- **THEN** the matching stop notice and committed status are published, and the HTTP response follows local turn shutdown

### Requirement: Authenticated route inputs
The gateway SHALL keep origin, authentication, user existence, owner-only checks, body size and parse errors in their original order when extracting route inputs.

#### Scenario: Authorization fails before parsing
- **WHEN** a protected route receives an unauthenticated or forbidden-origin request with invalid content
- **THEN** it returns the existing authentication or origin error before reading that content or invoking the operation

#### Scenario: Authenticated caller
- **WHEN** the current authenticated user sends a valid request
- **THEN** the route uses that user's identity, retains any owner-only check and handles the request with its existing body limit and error responses

### Requirement: Consistent chat stream persistence
The gateway SHALL apply the same validation, activity mapping, file tracking and stream accounting to individual frames and batches. Durable state SHALL commit before subscribers see an update.

#### Scenario: An existing path is reported again
- **WHEN** a single change and a batch refer to the same file path
- **THEN** the session keeps one entry for the path with its original decision and adds any new path once

#### Scenario: The stream write fails
- **WHEN** a changed file cannot be saved or a later frame fails within a batch
- **THEN** no partial stream, changed-file state, activity or notification from that transaction survives

#### Scenario: Live delivery
- **WHEN** the provider emits a single event or a batch
- **THEN** the gateway honors the same byte limits, skips internal approval replies, preserves the client event order, tracks tool timeouts and avoids saving an existing steering receipt again

#### Scenario: Failed or cancelled delivery
- **WHEN** a caller cancels an active write or a transaction fails
- **THEN** a started operation retains its place in the stream until the database replies and failed writes produce no client notification

#### Scenario: Statistics are rebuilt
- **WHEN** a session contains ordinary, tool, rollback and terminal events written in different batch sizes
- **THEN** the cached statistics agree with the log after a rebuild and the original frame order and client representation are preserved

### Requirement: Consistent chat history
The gateway SHALL preserve message ordering, reader authorization and public fields for existing and rebuilt history.

#### Scenario: An ordinary reply is rebuilt
- **WHEN** a sequence of ordinary requests and first replies is projected again from its journal
- **THEN** its message text, thinking, display metadata and order agree with the incremental result

#### Scenario: An inline receipt precedes another prompt
- **WHEN** a terminal receipt displays inside a turn and a later prompt appears
- **THEN** the prompt index and the history page identify that prompt at the same visible position

#### Scenario: A reader loads or repairs a page
- **WHEN** a reader requests history, including when a stale cache requires repair
- **THEN** the gateway checks access in the same transaction as the result, applies the existing paging limits and exposes only authorized fields

#### Scenario: An oversized chat page stops before the last reply
- **WHEN** the stored message limit cuts a page short while the latest reply has live text or tools
- **THEN** earlier messages keep their own content and calls, and a page containing the final reply includes the live update

### Requirement: WebSocket admission
The gateway SHALL preserve handshake deadlines, credential precedence and the order of initial WebSocket frames.

#### Scenario: An upgrade is rejected or interrupted
- **WHEN** a handshake fails negotiation or shutdown interrupts the write
- **THEN** the gateway stops before creating a session and a stalled write stays bounded

#### Scenario: A supplied credential is invalid or its owner is unavailable
- **WHEN** the current user authority denies the verified user or neither credential check admits the token
- **THEN** the gateway sends the same public error before closing with code 4001, and a denied user cannot fall back to paired node admission

#### Scenario: A connection starts successfully
- **WHEN** a client supplies a valid user credential, an accepted paired credential or no initial token
- **THEN** the first session event carries the client identifier and marks only the first two connections authenticated

#### Scenario: An old lookup completes after another login
- **WHEN** a credential or control check awaits the user authority and the login or socket is replaced
- **THEN** the old request cannot dispatch a control, publish the old identity, send a denial to the replacement or clear its access

### Requirement: Single consent transitions under the queue lock
The consent manager SHALL apply each batch approval with the same transition as an individual decision. It SHALL retain the existing selection, limits and release of the authority lease before callbacks.

#### Scenario: Two different batch cursors
- **WHEN** an authorized session or captured window includes eligible, expired and individual-only requests
- **THEN** only eligible in-scope requests are claimed, each emits one resolution with the original reason, and the next scan respects its own cursor and limit

#### Scenario: A request stops while awaiting an external decision
- **WHEN** a caller cancels an outstanding store authorization or drops its request
- **THEN** the operation stops without completing the pending action

#### Scenario: A concurrent steering message has to be replayed
- **WHEN** the provider rejects a concurrent message as busy or cancels both in-flight messages
- **THEN** the follow-up is delivered once and the caller receives a single steering receipt

### Requirement: Thread selection during updates
The gateway SHALL distinguish omitted fields in a thread edit from explicit resets during a provider switch. It SHALL preserve the existing ownership and saved agent restrictions.

#### Scenario: A thread receives a partial update
- **WHEN** an HTTP edit explicitly clears a branch or a tool reports a pull request with missing metadata
- **THEN** the HTTP edit clears the branch, missing tool metadata preserves the previous values and neither operation may edit another owner’s thread

#### Scenario: An owner edits a thread title
- **WHEN** a thread has a model and active provider session and its owner changes only the title
- **THEN** the model, provider, session and other omitted fields remain unchanged

#### Scenario: A turn switches providers without a replacement model
- **WHEN** an authorized turn switches to an available provider without specifying a model or effort
- **THEN** the next turn and the stored thread use the new provider without the previous model, reasoning effort or session

### Requirement: Consistent path and thread validation
The gateway SHALL reject malformed path components before the existing protected handlers run and validate access to each targeted thread before any dependent action.

#### Scenario: An invalid escape reaches a protected route
- **WHEN** a channel, store, plugin, agent integration, job, maintenance or consent route receives a broken percent escape or invalid UTF-8 in an identifier
- **THEN** it returns the existing bad-URL response without dispatch, and valid encoded data still follows the original login and decoding order

#### Scenario: A thread action has missing input or targets another owner
- **WHEN** the action lacks a required ID or prompt, or the thread is unavailable to the caller
- **THEN** missing data is reported before lookup and unavailable threads remain indistinguishable from missing threads, with no mutation or provider call

#### Scenario: A provider session is absent
- **WHEN** a caller interrupts, stops, deletes or sends to a thread without a provider session ID
- **THEN** the gateway sends no action to a made-up session, reports an inactive session on interrupt, and starts a fresh turn on send

#### Scenario: A route rejects an unsupported body
- **WHEN** an authenticated request to an affected endpoint has an unsupported media type
- **THEN** the response keeps its original status, error fields and content type, including the UTF-8 parameter on routes that previously supplied it

#### Scenario: An agent inspects the thread tool
- **WHEN** the full thread control definition is returned
- **THEN** its twelve actions and thirty-two fields match the existing interface and exclude the retired approval action, request ID and approval flag

### Requirement: Retired architecture endpoints
The gateway SHALL leave the former architecture endpoints unavailable and preserve existing diagram data, the rendering tool and WebSocket responses.

#### Scenario: An authenticated request addresses the retired route
- **WHEN** a signed-in client tries to read or write `/api/architecture`
- **THEN** the gateway returns 404, exposes no file contents and leaves the existing file unchanged

#### Scenario: An inventory references a test that starts a shared binary
- **WHEN** a gateway test invokes a shared binary launcher and refers to a route in that file
- **THEN** the inventory lists it with the binary references, keeps application-only tests separate and leaves the route status unchanged

### Requirement: Independent consent and store tests
The tests SHALL use independent state and retain their checks for ownership, audit, cancellation, and shutdown when sharing setup.

#### Scenario: An ownership check changes during a decision
- **WHEN** a consent test changes its ownership result or installs an audit hook
- **THEN** the change only applies to that case and every test keeps its original expected decision and callback order

#### Scenario: A caller abandons work before store shutdown
- **WHEN** the worker continues after its caller is cancelled
- **THEN** the test controls when the worker is released and verifies that shutdown waits for it even after an interrupted shutdown attempt

### Requirement: Isolated application fixtures
Application tests SHALL keep independent database directories, loopback listeners and session state when sharing setup.

#### Scenario: Run binary suites on a managed machine
- **WHEN** the Rust contract runner launches a plan, thread, chat or paired device test
- **THEN** the test uses an isolated server slot, its own database and a loopback listener without interfering with the managed gateway

#### Scenario: Reject failed startup
- **WHEN** a test gateway exits before readiness, advertises an invalid address or fails to start in time
- **THEN** the fixture reaps its child and reports the startup failure without using the advertised address

#### Scenario: Exercise standard routes without shared test state
- **WHEN** mobile, terminal, project, policy, secret or repository tests run through the contract build
- **THEN** each uses its original initial files and environment overrides, a fresh directory, a test-only identity and a separate process that is reaped on exit

#### Scenario: Clean up a finished application test
- **WHEN** an in-process test finishes its work with a fresh gateway
- **THEN** it signals the server, waits for shutdown under a deadline and removes the directory it created for the test

#### Scenario: Exercise ownership and WebSocket lifecycle
- **WHEN** ownership, shutdown and subscription tests construct a gateway
- **THEN** each uses its own directory and local port, and still checks the original authentication, consent, cancellation or cleanup outcome

#### Scenario: Exercise file operations with the initial chat menu
- **WHEN** a chat discovers file listing and requests a file change or a terminal command
- **THEN** listing returns the fixture entries without approval and protected operations only run after approval

#### Scenario: Start a thread without a personal chat
- **WHEN** a user tries to send before starting an unbound thread, then starts the thread
- **THEN** the send conflicts and start creates a private execution session that personal chat routes cannot open

#### Scenario: Forget an offline paired device
- **WHEN** a disconnected, stored device is forgotten
- **THEN** its permissions and credentials are also removed and a live gateway stays registered

#### Scenario: Synchronize an encrypted timeline
- **WHEN** a sender shares its native signed room key before sending the first event
- **THEN** a recipient processing both in one sync sees the original message

### Requirement: Cargo executable identification
The filtered gateway library runner SHALL validate and isolate the native test executable for either supported Cargo debug layout.

#### Scenario: Cargo uses a package-specific output directory
- **WHEN** the selected test artifact under the configured target has the gateway name and the matching build hash
- **THEN** the runner accepts it in the package output directory as well as the existing dependencies directory and runs only the private copy

#### Scenario: A different output is reported
- **WHEN** the location, package, output hash, file identity, manifest, target kind or test profile is inconsistent
- **THEN** the runner rejects the artifact without executing it

### Requirement: Paired device selection
The gateway SHALL respect platform, provider account and ownership boundaries when selecting a device for a thread.

#### Scenario: Repository device is pinned
- **WHEN** a thread has a pinned device
- **THEN** its path must match the platform and the device must support the requested provider or automatic selection

#### Scenario: The preferred provider runs on the second device
- **WHEN** more than one device advertises a provider type and repository generation has an account pinned to a later device
- **THEN** selection considers only that device, with no substitution when it is absent or incompatible, and a local checkout remains local

#### Scenario: Repository and provider pins disagree
- **WHEN** a provider account and its repository specify different devices
- **THEN** generation cannot dispatch to either device using the other device’s workspace

#### Scenario: Windows network workspace
- **WHEN** a thread or generation request uses a Windows network share with a double backslash prefix
- **THEN** a non-Windows device cannot be chosen, including when a pin refers to it

#### Scenario: A path is inside nested repositories
- **WHEN** a directory is inside more than one registered repository
- **THEN** only an owned device at the most specific boundary can be selected as the repository device

#### Scenario: Start an interrupted thread without a session
- **WHEN** an owner starts an interrupted thread without a session and the registered devices are offline
- **THEN** a directory within the owner's paired repository gives a device error, while a sibling directory and another user's path give the missing execution session error

### Requirement: Shared browser event delivery
The gateway SHALL preserve browser recipients and session boundaries for paired events and UI commands.

#### Scenario: An owner has several clients
- **WHEN** a paired event or UI command targets a particular chat
- **THEN** only authenticated browsers for that owner with the matching chat or no chat selected receive it, and changing the login or subscription invalidates queued delivery

#### Scenario: A command has no selected chat
- **WHEN** an owner sends a UI command without a chat
- **THEN** the owner's authenticated browsers receive it across chats and unrelated users do not

### Requirement: Plan route validation and failures
The gateway SHALL preserve the order of login, parsing and validation and the response for each integration operation.

#### Scenario: Invalid request from a signed-out client
- **WHEN** a request to create a run contains invalid input
- **THEN** the login requirement applies first, while apply and cleanup reject invalid options before requesting login

#### Scenario: Integration options and responses
- **WHEN** a client omits options or the integration service is unavailable
- **THEN** apply still requests cleanup by default, cleanup does not delete merged branches by default, and status and mutations keep their respective busy responses

### Requirement: Embedded shell scripts
The gateway SHALL ship the existing Bash, Zsh and PowerShell scripts byte for byte without relying on fixture files at runtime.

#### Scenario: Check an embedded asset
- **WHEN** a shell integration script is looked up by file name or enum variant
- **THEN** its full contents match the original expected bytes and retain their trailing newline and installation guard

### Requirement: Messenger session exchange
The native Messenger SHALL deliver authenticated device messages and read standard Matrix session exports without disabling sender, integrity or signature checks.

#### Scenario: Share a room key
- **WHEN** two native devices share an encrypted attachment or answer a room key request
- **THEN** the recipient can authenticate the message, import the session and read the event, and a tampered message or incorrect sender is rejected

#### Scenario: Restore saved session keys
- **WHEN** a user restores a standard export or a previous native backup
- **THEN** valid sessions survive reopening, invalid batches do not partially import, and truncated or altered signed sharing keys are rejected in live delivery
