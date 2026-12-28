## ADDED Requirements

### Requirement: Establish decentralized trust between independent gateways

Jait SHALL support mutually authorized connections between independently administered gateways without a mandatory central Jait service. Each side SHALL verify its counterpart and retain control over permitted users, actions and resources. Either side SHALL be able to revoke the connection. Trust SHALL NOT extend automatically to other peers.

#### Scenario: Two independently hosted assistants coordinate

- **WHEN** a home gateway and a friend's gateway establish a trusted connection and both users permit scheduling proposals
- **THEN** the assistants can exchange permitted candidate times without a shared administrator or central Jait account
- **AND** neither peer can read the other's calendar entries or invoke unrelated tools

#### Scenario: A trusted peer introduces a third gateway

- **WHEN** a connected peer forwards a request on behalf of an unapproved third gateway
- **THEN** withhold access unless the requesting party and delegation are independently authorized

#### Scenario: Trust is withdrawn before a retry

- **WHEN** a connection is revoked while a request is waiting for delivery
- **THEN** stop further delivery and reject new work under that connection
- **AND** distinguish unsent requests from previously delivered work whose outcome is unknown

### Requirement: Preserve authorization across agent protocols

Jait SHALL support cooperation with external assistants through compatible agent protocols. It SHALL check supported operations and enforce local identity, disclosure and approval rules before exchanging protected information or executing work. If a necessary restriction cannot be enforced, Jait SHALL decline the affected operation and explain the limitation.

#### Scenario: A compatible external assistant proposes a meeting

- **WHEN** the verified external assistant supports exchanging proposed times and the local user permits only that exchange
- **THEN** send only authorized candidate times and keep any booking or invitation pending until separately authorized

#### Scenario: An external assistant claims approval

- **WHEN** an external assistant says a local user approved a purchase but Jait lacks the required confirmation
- **THEN** withhold the purchase and follow the local confirmation process

#### Scenario: A protocol cannot preserve a required restriction

- **WHEN** an adapter cannot distinguish a draft from a request to publish
- **THEN** decline that transfer, explain the missing distinction and keep the draft private

### Requirement: Connect by invitation or trusted contact exchange

Jait SHALL support invitation links, QR codes and trusted contact exchange for connecting independent gateways. It SHALL identify the proposed peer and require mutual authorization before establishing trust.

#### Scenario: An invitation arrives as a link or QR code

- **WHEN** a user opens an invitation link or scans its QR code
- **THEN** show the same peer and choice to accept or decline in either flow
- **AND** leave the gateways unconnected if the recipient declines

#### Scenario: A trusted contact introduces a peer

- **WHEN** a user receives another gateway's contact details through a trusted contact
- **THEN** let the user initiate a connection without granting trust or resource access through the introduction alone
