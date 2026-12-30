## ADDED Requirements

### Requirement: Chat-only approval

The system SHALL execute ordinary Thread actions using the scope granted at admission. Only an interactive Chat can own an approval.

#### Scenario: An admitted work Thread uses project tools

- **WHEN** a Thread calls an ordinary tool within its authorized project and tool scope
- **THEN** the gateway executes it without an interactive approval even if the backing session has supervised Chat settings

#### Scenario: A scheduled agent uses its scoped tools

- **WHEN** a scheduled Thread uses its admitted scope to read a team room or run an ordinary project command
- **THEN** the gateway checks tool access, room membership and project boundaries and executes the allowed actions without a Chat prompt

#### Scenario: A scoped Thread starts its own child

- **WHEN** a scheduled Thread starts or resumes its child on the local Jait provider and the original source and creator records verify the same project, persona and tool scope
- **THEN** the gateway uses the recorded grant without asking in Chat

#### Scenario: A saved agent posts a Team Chat update

- **WHEN** an admitted Thread posts a passive update in a Team Chat room where its saved agent is a member
- **THEN** the gateway checks room membership and recipients and posts the update without asking in Chat

#### Scenario: Delegation exceeds the Thread grant

- **WHEN** a Thread tries to start or resume a child with wider scope or a Thread it lacks authority to operate
- **THEN** the gateway declines the action without waiting for approval

#### Scenario: Reload old activity

- **WHEN** a Thread contains permission events and actual tool results
- **THEN** only actual tool activity is shown, without decision controls

#### Scenario: An action has no Chat authorization

- **WHEN** an action needs a separate decision and no active originating Chat can own the decision
- **THEN** the gateway declines it immediately without executing it or queueing an approval

#### Scenario: An interrupted assignment has no recovery grant

- **WHEN** a scheduled check sees interrupted work without a current gateway restart marker
- **THEN** the check does not inherit authority to resume the work

#### Scenario: A Thread runs on a paired device

- **WHEN** a provider runs a Thread within the assigned device and project scope
- **THEN** the execution peer preserves its sandbox and resolves provider permission requests without waiting for a Chat

#### Scenario: Interactive Chat

- **WHEN** an interactive Chat requires consent
- **THEN** its approval flow remains available

#### Scenario: An assigned provider sends a partial tool request

- **WHEN** an active self-check receives a provider request identified by the same call ID as a pending qualified Jait tool in its own session
- **THEN** the gateway routes the request within the current assignment without creating any Chat approval or waiting for a reply

#### Scenario: The provider sends updates and callbacks back to back

- **WHEN** a provider sends a qualified pending tool update, a partial request, a completion and another request for that call
- **THEN** the Thread resolves each request against the updates that preceded it, so only the first request can use the pending identity

#### Scenario: An unbound request arrives in a restricted Thread

- **WHEN** the provider asks for native access beyond its grant, a completed call, a different session or a revoked assignment
- **THEN** the gateway refuses the operation immediately and creates no pending approval

#### Scenario: A provider only offers a permanent decision

- **WHEN** a provider asks a Thread to remember an authorization for later turns without offering a one-time option
- **THEN** the gateway cancels that request without saving a choice or asking in Chat
