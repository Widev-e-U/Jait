## ADDED Requirements

### Requirement: Preserve user notification ownership through mobile dispatch

The Rust gateway SHALL recheck the selected registration for every mobile send and confirm the exact current unread delivery for a persisted Thread or team notification before handing it to the provider.

#### Scenario: An unread Thread or team notice remains current

- **WHEN** the saved user notification is still present for the owner and the selected registration remains enabled and unchanged
- **THEN** deliver the same payload and link to that device without requiring a chat receipt

#### Scenario: The owner reads the notice on another device

- **WHEN** the owner reads the notification before the delayed mobile send
- **THEN** suppress that send and preserve the read receipt and deduplication history
- **AND** allow a read synchronization event to reach eligible devices

#### Scenario: A delivery cannot be confirmed

- **WHEN** the original notification expires, is missing, belongs to another user, differs from the stored payload, has only an external receipt or cannot be read
- **THEN** skip the send without changing other deliveries or registrations

#### Scenario: A device changes while delivery waits

- **WHEN** the selected device is disabled, unregistered, transferred or its token changes before provider handoff
- **THEN** send no alert, test push, alarm or dismissal to that stale registration
- **AND** do not reroute the payload or remove the replacement registration

#### Scenario: A receipt-free send remains authorized

- **WHEN** an independent payload, test push, alarm or clearance targets a still eligible device
- **THEN** preserve the existing payload, eligibility rules and resolving-device exclusions without requiring a stored unread notification
