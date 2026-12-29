## ADDED Requirements

### Requirement: Order saved notification replay with later acknowledgements

The Rust gateway SHALL enqueue a successful notification reconnect snapshot on the original authorized socket before live clearances from later reads on the same database worker. It SHALL preserve the existing user and session checks, bounded queues, deadline and message format.

#### Scenario: Another device reads during reconnect

- **WHEN** the worker has loaded unread chat and user notifications for a reconnecting device and a different device of the same owner then reads both
- **THEN** the reconnecting device receives the snapshot before the two clearances even if the subscription task is suspended
- **AND** resuming that task does not replay the older unread state

#### Scenario: A read precedes the subscription

- **WHEN** an authorized device subscribes after both reads have committed
- **THEN** its snapshot shows the chat as read and the user delivery without its original payload

#### Scenario: A socket is replaced or access changes

- **WHEN** a socket is replaced or reauthenticated during lookup or a session is inaccessible
- **THEN** the old request sends nothing to the changed connection and inaccessible chat state is withheld
- **AND** an enqueue failure cannot disconnect a replacement

#### Scenario: A lookup fails or expires

- **WHEN** the worker cannot obtain notification state or the subscription expires before enqueue
- **THEN** no stale or empty replacement is published and the authorized socket remains usable

#### Scenario: The original recipient is too slow

- **WHEN** a successful lookup finds the same authorized socket with a full queue
- **THEN** retire only that socket without waiting for capacity
