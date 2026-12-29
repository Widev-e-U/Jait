## ADDED Requirements

### Requirement: Discover paired resource workers

The gateway SHALL list only ready Windows desktop workers advertising the resource-worker capability and backed by a current paired node credential for the authenticated requester.

#### Scenario: An owner discovers a paired worker

- **WHEN** the authenticated owner approves a list request and the worker has a current paired credential
- **THEN** the gateway returns the worker ID, name, sharing setting and terminal permission

#### Scenario: A worker registration has no current paired authority

- **WHEN** an approved list request finds an unpaired worker or one whose credential no longer matches the requester and node
- **THEN** the gateway omits the worker

#### Scenario: Remote work is outside discovery

- **WHEN** a caller submits a remote job action
- **THEN** the discovery adapter refuses the action without dispatching a request
