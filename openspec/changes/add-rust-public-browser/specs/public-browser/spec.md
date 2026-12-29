## ADDED Requirements

### Requirement: Approved public browsing
The gateway SHALL support individually approved public HTTP and HTTPS navigation in an isolated chat browser.

#### Scenario: Approve an external URL
- **WHEN** an owner approves browser.open or browser.navigate for a public website in a non-secret chat with no active preview
- **THEN** the gateway opens the site in a temporary browser and returns an inspection of the authorized page with a live viewer

#### Scenario: Preserve private control
- **WHEN** a chat has an active project preview, private takeover, revoked approval or secret session
- **THEN** the tool cannot replace it or publish its private page through public navigation

### Requirement: Replaceable public browser engine
The public launcher SHALL default to Obscura and allow only an explicitly configured, supported alternative. Local project launches SHALL retain their existing engine and network policy.

#### Scenario: Choose the browser
- **WHEN** a configured owner approves a public URL with the default configuration
- **THEN** the gateway uses the prepared Obscura image and sends the URL only through the private control channel

#### Scenario: Unavailable browser
- **WHEN** the configured public engine is unknown, unprepared or cannot satisfy a required control
- **THEN** the affected operation fails without downloading code or replaying the action with another engine

#### Scenario: Live control
- **WHEN** the owner opens the private viewer for a public page
- **THEN** it shows the same session through the existing authenticated viewer path and routes owner input to that session

### Requirement: Browser controls in chat
The chat frontend SHALL display the authenticated live viewer for the current conversation and offer controls supported by that session.

#### Scenario: Reviewing browser capabilities in Settings
- **WHEN** an owner filters for browser actions on a narrow or wide screen
- **THEN** each registered tool appears once with its complete description, including approval requirements, and a distinct label if available

#### Scenario: An isolated public page is ready
- **WHEN** the Rust gateway supplies a public browser session and a viewer URL
- **THEN** the panel uses the owner's viewer grant and shows the current address, navigation, refresh and control handoff without offering project restart or Chrome DevTools

#### Scenario: The initial status is pending
- **WHEN** the chat is waiting for its authenticated session or the browser is starting
- **THEN** the panel and address bar share a status request and show the connection in progress

#### Scenario: A session response identifies another conversation
- **WHEN** a status or control response identifies another chat
- **THEN** the panel ignores its address, viewer, recovery and sharing information

#### Scenario: Browser control or the active browser changes while a request is pending
- **WHEN** a newer handoff arrives or a replacement session becomes active before a previous request completes
- **THEN** the panel keeps the current owner and address and ignores stale responses for the old browser

#### Scenario: A saved workflow opens a URL
- **WHEN** a background job has approval for the workflow but reaches a URL step
- **THEN** the gateway refuses the navigation without an interactive decision, and running the workflow in chat still requires approval of that exact URL

#### Scenario: A nested browser driver fails
- **WHEN** a workflow action or browser task has announced a step and the driver reports an error
- **THEN** chat receives a failed result for the same action without raw driver text, typed values, image content or paths

#### Scenario: An isolated browser closes
- **WHEN** a public session ends
- **THEN** the panel does not persist the public page for automatic recovery or offer to reopen it without a fresh approval

#### Scenario: A tool has no live page
- **WHEN** a call manages profiles or saved workflows, queries or retrieves a recording, fails to open a page or closes the active browser
- **THEN** the call's transcript remains available without creating an empty viewer

#### Scenario: A private capture is suppressed
- **WHEN** a tool reports a suppressed or secret-safe capture
- **THEN** its activity card hides the title, address, page details, target and image

#### Scenario: Browser actions inside a tool chain
- **WHEN** a script, task or workflow emits a nested browser tool event
- **THEN** the transcript displays the browser result once and retains any enclosing agent group

#### Scenario: A browser result arrives in an existing tool group
- **WHEN** a browser activity card arrives after earlier results were automatically collapsed
- **THEN** the group shows the new activity unless the user closed it manually

#### Scenario: A browser action fails
- **WHEN** the gateway rejects navigation or capture
- **THEN** the transcript reports the failure and does not display a previously saved file at the requested path

#### Scenario: The user answers a browser handoff
- **WHEN** a handoff answer is being submitted
- **THEN** the panel keeps the viewer in place and the prompt prevents a second answer until the request succeeds or fails

#### Scenario: An existing project preview is used
- **WHEN** a project preview or a legacy gateway reports its usual live session
- **THEN** the existing controls and recovery behavior remain available

#### Scenario: An IPv6 loopback URL is used with the local container helper
- **WHEN** a local HTTP or HTTPS preview points to IPv6 loopback
- **THEN** the helper maps only the hostname to the container host alias, keeping the port, path and query
- **AND** other IPv6 hosts and non-web URLs stay unchanged, and public browsing continues to reject loopback

### Requirement: Transport isolation
The gateway SHALL restrict all public browser connections to validated public web destinations without granting host network access.

#### Scenario: Unsafe destination
- **WHEN** any main page, redirect or subresource resolves to a private, loopback or metadata address
- **THEN** the connection is refused before contacting that address

### Requirement: Reviewed page evaluation
The gateway SHALL require a separate interactive decision to evaluate JavaScript, pinned to the current public document and uninterrupted sharing grant.

#### Scenario: The page or control changes during review
- **WHEN** the current document changes or the owner takes control before an evaluation is approved
- **THEN** the gateway rejects that evaluation and never replays it on another page

### Requirement: Reusable browser
The gateway SHALL retain a session scoped browser for authorized actions and clean it up on stop.

#### Scenario: Same site actions
- **WHEN** the owner permits inspection, interactions, screenshots and further navigation on the approved site
- **THEN** those operations use the current browser and existing consent and sharing checks

#### Scenario: Stop or revoke
- **WHEN** the owner closes the browser or revokes control
- **THEN** stale agent requests cannot publish further results and closing ends the live transport

#### Scenario: Repeated sharing
- **WHEN** a browser is already shared and the client repeats the same share request
- **THEN** the current sharing interval continues and evaluation still requires an individual review

#### Scenario: Private handoff
- **WHEN** the owner uses the browser privately and then shares it again
- **THEN** private logs, request history, stale page details and prior decisions stay unavailable to the agent

#### Scenario: Acting on a snapshot
- **WHEN** the agent uses a role selector supplied by the browser or a visible label beyond the first snapshot entries
- **THEN** the browser checks for a unique matching control in the same document before applying a reviewed action

#### Scenario: Switching sites during a task
- **WHEN** a task proposes a navigation outside the shared origin
- **THEN** the task stops before replacing the browser and the owner can approve a separate navigation
