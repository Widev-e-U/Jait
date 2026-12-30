## ADDED Requirements

### Requirement: Expand displayed chat images
Jait SHALL let users open a displayed chat image in the shared viewer by click, tap, or keyboard without leaving the conversation.

#### Scenario: An image is embedded in an assistant reply
- **WHEN** a user activates a screenshot, GIF, or other loaded Markdown image
- **THEN** the viewer displays the same image with zoom, pan, reset, and close controls
- **AND** closing the viewer restores focus to the image trigger

#### Scenario: A reply finishes while the viewer is open
- **WHEN** a reply finishes and the same image remains in the message
- **THEN** the viewer stays open at the current zoom without requesting the image again

#### Scenario: An image has a link destination
- **WHEN** a message includes a linked image
- **THEN** expanding the image does not follow the link or download a file
- **AND** the destination remains accessible separately

#### Scenario: A user adds an image during a reply or opens a tool result
- **WHEN** a user activates a displayed image from a follow-up message or tool result
- **THEN** the same viewer opens without changing or submitting a message

### Requirement: Preserve image access boundaries
Jait SHALL preserve the existing image source, session, and consent checks.

#### Scenario: Protected and remote images
- **WHEN** a user expands a protected image
- **THEN** the viewer reuses the loaded image without an additional gateway request
- **AND** remote images requiring consent have no preview or viewer until approved

#### Scenario: No image is available
- **WHEN** an attachment has no preview data or an image request fails
- **THEN** a fallback is shown without a viewer trigger
