## ADDED Requirements

### Requirement: Ordered ACP delivery under transient load

The Rust gateway SHALL deliver ordered provider updates through a temporary storage or consumer delay while buffered work fits its configured bounds.

#### Scenario: An ACP provider emits a burst

- **WHEN** a provider sends more updates than the immediate delivery queue can hold and the chat writer resumes within the delivery budget
- **THEN** the gateway delivers those updates in order and completes the turn after persisting them
- **AND** the provider receives one prompt

#### Scenario: Control work arrives during a backlog

- **WHEN** approval, cancellation, or a provider response arrives while provider updates are waiting for delivery
- **THEN** the gateway continues serving control work and respects the turn's update order

#### Scenario: Delivery stays blocked

- **WHEN** delivery cannot resume within its allowed time or storage budget
- **THEN** the affected turn reports the local delivery failure and its committed output remains available

### Requirement: ACP stream replay

The Rust gateway SHALL keep persisting ACP updates when the live client cannot keep up.

#### Scenario: The live client falls behind

- **WHEN** the live client's send queue cannot accept another committed batch
- **THEN** the client can recover from the last events it received using the ordinary replay path
- **AND** provider delivery continues independently of that client
