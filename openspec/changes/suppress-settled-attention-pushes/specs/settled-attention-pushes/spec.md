## ADDED Requirements

### Requirement: Check that mobile attention remains pending at dispatch

Before dispatching a queued mobile question or approval notification, the gateway SHALL confirm that the notice has a current unread receipt for its owner and that its review has not expired. A resolved, dismissed, expired or unconfirmed receipt SHALL suppress the queued raise. The gateway SHALL preserve normal resolution and clear notifications.

#### Scenario: An answer arrives while a mobile notification waits to send

- **GIVEN** a question or approval notification is queued for an owner's linked device
- **WHEN** the owner resolves it through another authorized surface before transport begins
- **THEN** suppress the queued raise and deliver the existing clear event
- **AND** keep the accepted decision as the only resolution

#### Scenario: The review expires or the receipt is unavailable

- **WHEN** the question or approval expires, its notification is dismissed, or its receipt cannot be confirmed under the same owner
- **THEN** skip mobile transport for that raise
- **AND** leave the existing decision state unchanged by the delivery attempt

#### Scenario: The owner still has a pending review

- **WHEN** the queued notice has a current unread receipt for its owner and has not expired
- **THEN** use the existing push payload and registered devices for that owner
- **AND** retain the link to the same pending interaction
