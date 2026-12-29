## ADDED Requirements

### Requirement: Notify the owner of a fresh goal verification pause

The Rust gateway SHALL use the existing chat attention delivery for a newly paused goal after two unsuccessful completion reviews of unchanged source and evidence. It SHALL preserve the chat owner's notification settings and visibility boundaries.

#### Scenario: An owning turn settles at a verification pause

- **WHEN** a goal's owning turn settles with a saved verification retry pause from that iteration
- **THEN** the gateway records and publishes the usual owner-scoped attention notification with the verification-pause title, a bounded preview and a link to the chat
- **AND** the notification uses the existing read state and preserves hidden verification details

#### Scenario: A goal is created during the turn

- **WHEN** a chat starts a turn without a goal and saves a goal with a fresh verification pause before that turn finishes
- **THEN** the gateway advances that goal once and sends the owner the same verification alert
- **AND** a later ordinary turn leaves the unchanged pause alone

#### Scenario: A different pause or a previous turn settles

- **WHEN** the current state is a manual pause, a budget pause, or a verification pause from a previous turn
- **THEN** no verification-pause notification is recorded

#### Scenario: The alert is stale or no longer authorized

- **WHEN** the owner resumes or replaces the goal, the chat is deleted, or ownership changes before notification recording
- **THEN** the stale verification notification is suppressed


#### Scenario: A selected goal changes before settlement

- **WHEN** another writer changes the chat owner, replaces the goal or advances its revision after the route selects the current goal
- **THEN** the former turn cannot advance that selected goal or its replacement
- **AND** no stale pause notification is generated
