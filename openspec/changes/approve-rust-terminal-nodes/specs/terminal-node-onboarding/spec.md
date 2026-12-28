## ADDED Requirements

### Requirement: Browser approval for a terminal node

The Rust gateway SHALL support short-lived, authenticated browser approval for a node selected during first-run terminal setup.

#### Scenario: Approver is already signed in

- **WHEN** a terminal user selects Node and enters the Rust gateway URL
- **THEN** the terminal displays a link to that gateway
- **AND** the signed-in browser shows the requesting device and the access to be granted
- **AND** the user can enable individual node abilities and approve directly from that page

#### Scenario: Approver signs in with OIDC

- **WHEN** a signed-out user opens the terminal's approval link and selects the configured OIDC provider
- **THEN** the browser returns to the same approval request after sign-in
- **AND** sign-in alone grants no device access

#### Scenario: Approval is missing or request expires

- **WHEN** a pending request is denied, expires, or is polled without its terminal-held secret
- **THEN** the gateway does not issue device credentials through that request

#### Scenario: An older gateway does not support browser pairing

- **WHEN** the initial browser pairing probe receives HTTP 401, 404, or 405
- **THEN** the terminal continues with the existing gateway sign-in flow
- **AND** the gateway must still authenticate the user before node pairing

### Requirement: Chat in a trusted node project

After browser approval, the terminal SHALL connect the node and open terminal chat in a project scoped to the locally trusted folder and approved device.

#### Scenario: Open a trusted folder

- **WHEN** the browser approves the node and the terminal user trusts the current folder
- **THEN** the terminal connects automatically and opens chat
- **AND** the gateway records or reuses the project for that folder on that node
- **AND** the terminal user can select a provider and model and send a chat message

#### Scenario: Decline folder trust

- **WHEN** the terminal user declines trust for the current folder
- **THEN** the terminal does not register that folder or open a project chat for it

#### Scenario: Search in a trusted folder

- **WHEN** terminal chat searches from a trusted folder on its connected node
- **THEN** search results are scoped to validated paths within that folder
