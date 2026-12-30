## ADDED Requirements

### Requirement: Respect chat mode for external requests

Before direct or provider calls in Full Access, Jait SHALL steer the agent to assess intent, destination, data and consequences. The agent MAY send a clearly appropriate, authorized request. When unsure it SHALL ask in chat and wait for agreement before calling the tool. Full Access SHALL omit the approval strip for external requests. Supervised mode SHALL retain tool approval. Both modes SHALL enforce independent safeguards and current permissions.

#### Scenario: A routine search is clearly appropriate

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

#### Scenario: The owner switches to Supervised

- **WHEN** the same provider submits a new request requiring review after the chat switches to Supervised
- **THEN** Jait waits for the owner's decision before sending that request
- **AND** rejecting the request prevents dispatch

#### Scenario: The request fails a safety check

- **WHEN** a Full Access request uses a disabled tool, a forbidden destination or a revoked grant
- **THEN** Jait refuses the request without dispatch

#### Scenario: A caller has separate authority

- **WHEN** a generic client or supervised handoff submits a request referencing a Full Access chat
- **THEN** the gateway enforces the caller's own scope and review policy

#### Scenario: A work thread changes providers

- **WHEN** an existing thread switches providers and the new provider requests an external action beyond the thread's authority
- **THEN** the gateway keeps the thread's scope and declines the action without sending the request or queuing an approval
- **AND** the thread's stored mode stays unchanged

#### Scenario: The request includes an independent commitment

- **WHEN** an external action requires a separate decision such as confirming delivery of a message
- **THEN** Jait preserves that decision and does not add another prompt just for contacting an external service
