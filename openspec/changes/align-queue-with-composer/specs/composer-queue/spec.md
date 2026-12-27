## ADDED Requirements

### Requirement: Pending messages share composer controls
The UI SHALL present steering and queued messages in a shared composer surface with dedicated space for content and accessible controls.

#### Scenario: Mixed queue on mobile
- **WHEN** a pending steer and a queued message appear together
- **THEN** the steer describes its timing, the next message keeps its position and neither preview overlaps buttons
- **AND** toolbar icons match the 16 px composer icons and compact touch buttons match the composer action buttons

#### Scenario: Desktop and keyboard controls
- **WHEN** a user opens the steering menu with the keyboard or clicks a queue action
- **THEN** the named action applies to the selected message, and pending steers cannot be edited, held or reordered

#### Scenario: Long text and attachments
- **WHEN** the user expands, edits or reorders a queued message
- **THEN** text, attachments, draft preservation and drag behavior remain available without horizontal overflow

#### Scenario: Sending during a response
- **WHEN** a draft can steer or queue while a response is running
- **THEN** both parts of the send control use the same height and standard icons and expose the existing actions and keyboard shortcuts
