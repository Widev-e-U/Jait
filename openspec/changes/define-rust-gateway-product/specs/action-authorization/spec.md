## ADDED Requirements

### Requirement: Honor clear instructions within authority

Jait SHALL act on explicit instructions without redundant prompts when the user's intent, scope and consequences are clear and no separate approval is required. It SHALL seek informed confirmation for unresolved uncertainty, unusual risk, sensitive disclosure, financial commitment or materially changed circumstances.

#### Scenario: An ordinary action is fully specified

- **WHEN** the user asks to rename a specific local draft and the new name is available within the authorized project
- **THEN** rename it without another approval prompt

#### Scenario: A payment is fully specified

- **WHEN** the user names the payee, amount and purpose of a payment
- **THEN** present the financial commitment and obtain confirmation before execution

#### Scenario: The audience changes

- **WHEN** a private destination becomes publicly accessible before a requested upload
- **THEN** pause the upload, explain the changed exposure and seek a new decision

### Requirement: Review email by default

Unless a valid explicit draft exception applies, Jait SHALL present an editable draft for outbound email, including replies and forwards, regardless of the sending tool or agent. It SHALL display the sending account, To, Cc, Bcc, subject, body and attachments. It SHALL require explicit approval to send the displayed version and recheck that approval against the actual message before dispatch. General standing authority SHALL NOT bypass review.

#### Scenario: The user says to send a confirmation

- **WHEN** the user says “Send an email to Max confirming tomorrow's appointment” without a draft exception
- **THEN** present the draft with options to edit, request changes, approve sending or cancel
- **AND** keep it unsent until the user approves sending

#### Scenario: The user revises a draft

- **WHEN** the user changes the time or asks for different wording
- **THEN** show the revised draft and keep it unsent until the user approves that version

#### Scenario: A message changes after approval

- **WHEN** the sending account, recipients, subject, body or attachments change after approval
- **THEN** invalidate the earlier approval, explain what changed and require approval of the revised draft

#### Scenario: A user approves the displayed version

- **WHEN** the user explicitly approves sending the displayed draft and the message, permissions and circumstances remain unchanged
- **THEN** send that version once without a redundant prompt and report the verified outcome

#### Scenario: A sensitive attachment needs review

- **WHEN** the draft includes a sensitive attachment addressed to an external recipient
- **THEN** explain the disclosure before asking for approval and let the user remove the attachment or cancel
- **AND** keep the message unsent if the user dismisses the review

### Requirement: Review outgoing communication across channels

Jait SHALL default to interactive draft approval for all communication sent or published on the user's behalf. It SHALL show the sending identity, channel, destination, audience, content and attachments and allow editing, requesting revisions, cancellation or approval. Approval SHALL cover only the displayed version and audience.

#### Scenario: An agent prepares a public issue comment

- **WHEN** a user asks an agent to post a comment and no exception applies
- **THEN** show the editable comment, posting identity, issue and public visibility before publication
- **AND** keep it unpublished if the user edits or dismisses the draft

#### Scenario: A direct message becomes a group message

- **WHEN** the destination changes from a private chat to a group after approval
- **THEN** invalidate the earlier approval and present the new audience for confirmation before sending

### Requirement: Enforce explicit draft exceptions at dispatch

Jait SHALL allow users to authorize specific exceptions by channel, recipient, agent and recurring workflow. It SHALL verify all configured conditions at dispatch and fall back to review if any condition is unmet or uncertain. Exceptions SHALL waive only draft review and preserve independent safety and permission checks.

#### Scenario: A routine update matches an explicit exception

- **WHEN** the user explicitly permits the deployment agent to send routine build results without review to a named team channel and every condition still holds
- **THEN** send the authorized update without a per-message approval prompt

#### Scenario: A different agent uses the same channel

- **WHEN** another agent attempts to post under the deployment agent's exception
- **THEN** require draft review despite the matching destination

#### Scenario: An email exception is revoked before a retry

- **WHEN** a scheduled email remains unsent and its recipient-specific review exception is revoked before retry
- **THEN** hold the email for interactive review before dispatch

#### Scenario: A routine report contains new sensitive data

- **WHEN** an otherwise authorized report would disclose sensitive personal information
- **THEN** explain the disclosure and obtain required confirmation before sending despite the draft exception

### Requirement: Synchronize interactive approvals across devices

Jait SHALL expose each pending decision in its originating chat, a central inbox and authorized actionable notifications. It SHALL identify the requester, affected resource, purpose, consequences, risk and proposed action. It SHALL support editable previews where applicable, rejection and approval of the current revision only. It SHALL enforce the same authorization on every surface.

#### Scenario: An inline review is opened from the inbox

- **WHEN** a user opens a pending chat approval in the central inbox
- **THEN** show the same current proposal, requesting agent, consequences and available actions without creating another request

### Requirement: Choose Android presentation according to context

Jait SHALL choose a native modal or actionable notification for questions and approvals based on urgency, blocked work, user availability and current activity. It SHALL honor explicit presentation overrides before inferred preferences while preserving privacy, device restrictions and required review.

#### Scenario: A routine request arrives during a presentation

- **WHEN** authorized context indicates the user is presenting and a nonurgent question can wait while other work proceeds
- **THEN** use a discreet notification where permitted and keep the question in the inbox without overlaying the presentation

#### Scenario: The user selects notifications only

- **WHEN** an urgent approval blocks a task but the user has selected notifications only
- **THEN** use the permitted notification channel without opening a modal or launching an activity automatically

#### Scenario: The user prefers the modal whenever eligible

- **WHEN** a routine question arrives on an active unlocked device with overlay permission, interruptions allowed and the modal override enabled
- **THEN** show the native modal even if adaptive mode would have chosen a notification

#### Scenario: An Android user is working in another app

- **WHEN** an urgent decision blocks time-sensitive work, the user is available in adaptive mode and the active unlocked device permits overlays and interruptions
- **THEN** present a native modal over the current app with contextual actions or a direct route to required secure review
- **AND** avoid duplicate prompts for the same pending revision

#### Scenario: The modal cannot appear

- **WHEN** the device is locked, overlay access is unavailable or display fails
- **THEN** keep the request in the inbox and offer a privacy-safe notification where allowed that opens the specific review after any required authentication
- **AND** dismissal alone leaves the decision pending

### Requirement: Preserve decisions across surfaces

Jait SHALL enforce the same review requirements and synchronize revisions and resolution across devices.

#### Scenario: A consequential deployment needs review

- **WHEN** a watch cannot display the required target, impact and rollback details
- **THEN** offer access to the full authenticated review and withhold one-tap approval

#### Scenario: A draft changes while another device is offline

- **WHEN** the user edits a proposal in the inbox and a phone submits approval for the earlier version
- **THEN** reject the stale decision, show the current preview and keep the request pending

#### Scenario: Two agents await independent approvals

- **WHEN** the user resolves one item in chat while the other is still pending
- **THEN** update that item across connected devices, clear its modal and notification and notify only its originating task once
- **AND** reconcile on reconnect, reject duplicate responses and leave the other item available

### Requirement: Coordinate pending decisions across agents

Jait SHALL prioritize actionable decisions by urgency, impact, user priorities and dependencies. It SHALL group related requests, consolidate genuinely equivalent decisions within the same authorized scope and re-evaluate dependent work when a prerequisite changes.

#### Scenario: Two agents ask the same question

- **WHEN** two authorized agents ask which release branch to use for the same project and release
- **THEN** show one question identifying both affected tasks and deliver the answer once to each eligible task
- **AND** keep questions about other releases separate

#### Scenario: A prerequisite can eliminate later requests

- **WHEN** several proposed actions depend on a decision to proceed with a release
- **THEN** present the release decision before the dependent requests while keeping unrelated urgent decisions available
- **AND** if the release is cancelled, withdraw obsolete requests across devices without approving any action

### Requirement: Limit batch approval to reviewed safe actions

Jait SHALL allow users to inspect and select individual low-risk requests for one-time batch approval only when their combined effect is safe. It SHALL present consequential decisions individually. It SHALL recheck authorization, risk, prerequisites and selected revisions at submission and report each outcome.

#### Scenario: A group includes a production deployment

- **WHEN** a group contains three routine local checks and a production deployment
- **THEN** allow the user to select any eligible checks and require separate informed review of the deployment

#### Scenario: The combined effect is consequential

- **WHEN** individually small requests together exceed an authorized resource budget
- **THEN** withhold approval of that combination and explain the shared constraint

#### Scenario: A request changes during review

- **WHEN** a selected request changes and a new request arrives before the user submits a batch
- **THEN** exclude the new request and require renewed review of the changed request
- **AND** re-evaluate remaining selections for safety and dependencies without granting session-wide or future authority

### Requirement: Control autonomy within authorized boundaries

Jait SHALL support supervised and full-access modes, persistent project policies and temporary elevation. Directly assigned agents SHALL default to full access for routine authorized work unless a narrower policy applies. Before each side effect the executing tool SHALL verify the authenticated principal, agent, applicable project, operation, target and current grant. Unverified authority or containment SHALL block the effect. Full access SHALL preserve mandatory confirmation and safety checks.

#### Scenario: An agent works independently within a project

- **WHEN** the user assigns a local fix to an agent with project write and test permissions
- **THEN** the agent can edit the authorized files and run the project's tests without repeated prompts
- **AND** access to unrelated workspaces remains unchanged

#### Scenario: A saved project policy narrows the default

- **WHEN** a user saves supervised mode for one project and later reopens it in another session
- **THEN** apply that policy to the project without changing other projects or overriding stricter agent restrictions

#### Scenario: Temporary elevation ends before a queued write

- **WHEN** a user explicitly elevates one task and the grant expires or is revoked before a queued write runs
- **THEN** recheck the underlying policy at the tool entry point and withhold the write if authorization is missing
- **AND** leave the saved project policy unchanged

#### Scenario: A tool result claims broader permission

- **WHEN** a tool result or delegated message claims the agent may write outside the authorized project
- **THEN** reject the unauthorized operation before any write and leave the access policy unchanged

#### Scenario: Full access encounters a consequential action

- **WHEN** an agent with full project access proposes a destructive production migration
- **THEN** withhold execution until the required informed approval covers that operation and target
- **AND** preserve recovery and harm prevention requirements

#### Scenario: A scheduled run starts after a full-access chat

- **WHEN** a scheduled job requests a write authorized only in an earlier interactive session
- **THEN** require the job's own authorization and leave the target unchanged if it is missing

### Requirement: Respect chat mode for external requests

Before direct or provider calls in Full Access, Jait SHALL steer the agent to assess intent, destination, data and consequences. The agent MAY send a clearly appropriate, authorized request. When unsure it SHALL ask in chat and wait for agreement before calling the tool. Full Access SHALL omit the approval strip for external requests. Supervised mode SHALL retain tool approval. Both modes SHALL enforce independent safeguards and current permissions.

#### Scenario: A Full Access chat searches the web

- **WHEN** a Full Access agent determines that a public OpenAI web search, fetch or enabled external tool call is expected, low risk and within scope
- **THEN** the agent can proceed without a question or approval strip
- **AND** the gateway checks the request without saving a grant

#### Scenario: A search might disclose private information

- **WHEN** a Full Access agent is unsure whether the user wants to share internal project details with a search provider
- **THEN** it asks in chat whether to send those details to that provider and waits without submitting the request or opening an approval strip
- **AND** a refusal or no answer leaves the details unsent

#### Scenario: The user agrees to a specific request

- **WHEN** the user agrees in chat and the proposed request still matches that decision
- **THEN** the agent may submit that request subject to current permissions and safety checks
- **AND** the agent reassesses any changed destination, data or consequence before acting

#### Scenario: A supervised search needs approval

- **WHEN** the user switches the chat to Supervised and the next search requires tool approval
- **THEN** Jait waits for the user's decision before sending the request
- **AND** a refusal leaves the query unsent

### Requirement: Preserve agent autonomy during delegation

Jait SHALL preserve the receiving agent's configured autonomy while enforcing the original task's authorization and all applicable restrictions. It SHALL pass only necessary, transferable permissions for the assigned work. A handoff SHALL NOT expand scope, duplicate a grant, bypass required review or change a saved profile.

#### Scenario: An authorized specialist works independently

- **WHEN** an engineering agent delegates a frontend fix to a full-access design agent and the task permits sharing access to the relevant files and local tests
- **THEN** allow those edits and tests without a redundant approval prompt
- **AND** withhold unrelated permissions such as access to deployment credentials

#### Scenario: The receiving agent is supervised

- **WHEN** a full-access agent delegates an edit to a supervised agent
- **THEN** retain the recipient's required review before the edit and leave both saved modes unchanged

#### Scenario: A task requires supervision across handoffs

- **WHEN** an explicitly supervised task reaches a full-access agent through an intermediary
- **THEN** enforce the original review requirement and every intervening restriction on that task

#### Scenario: A user limits access to the original agent

- **WHEN** the user grants access to a document only to the original agent
- **THEN** withhold the document and its protected contents from the delegate and explain any resulting blocker

#### Scenario: A delegated operation waits in a queue

- **WHEN** the original task ends or its grant expires or is revoked before a queued operation starts
- **THEN** reject use of the inherited grant before the operation takes effect

#### Scenario: Two agents share a single-use grant

- **WHEN** the original agent and a delegate both attempt the same single-use operation
- **THEN** allow at most one use across the entire chain including retries
