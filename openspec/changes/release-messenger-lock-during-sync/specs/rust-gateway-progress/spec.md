## ADDED Requirements

### Requirement: Revalidate background Messenger sync before processing

The gateway SHALL allow an owner's leave command to finish while a background sync response is held. It SHALL discard an obsolete response before processing any key material or applying room changes.

#### Scenario: An owner leaves during a delayed sync

- **GIVEN** a joined room and a background request for that room whose reply has not arrived
- **WHEN** the owner leaves
- **THEN** the leave completes before the fixture releases the response
- **AND** the stale reply cannot restore membership or access to notification artwork
- **AND** an intervening sync cannot repeat stale key work

#### Scenario: A session is replaced or has already applied a newer update

- **WHEN** the connection generation or applied sync count changes before the previous reply is processed
- **THEN** the previous reply cannot affect the new session, persist its cursor or start processing a device key

#### Scenario: The owner rejoins later

- **WHEN** the owner rejoins and the next current sync confirms membership
- **THEN** the original room and its authorized content are accessible again
- **AND** an unsuccessful join cannot restore the room
