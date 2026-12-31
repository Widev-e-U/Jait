## ADDED Requirements

### Requirement: Show the current chat's live browser

The chat SHALL display one authenticated browser viewer when an isolated browser becomes available for that chat.

#### Scenario: An action finishes after an empty session read
- **WHEN** the panel sees no viewer during startup and a browser action subsequently completes without a ready event
- **THEN** the panel checks the authenticated session again and shows its viewer without requiring a chat reload

#### Scenario: A live notification precedes the tool row
- **WHEN** a ready preview event for the open chat arrives before its browser call appears
- **THEN** chat opens the scoped viewer and keeps one connection when the row arrives

#### Scenario: Returning to a chat with an older browser action
- **WHEN** a new message has hidden the panel and the owner leaves and returns to a chat that used a browser
- **THEN** chat may reattach the current verified viewer without reviving an expired browser or using stored page contents

#### Scenario: Preview lookup finds no session
- **WHEN** a check returns no viewer and there is no stopped session to recover
- **THEN** the panel leaves the transcript clear while it remains able to accept a later ready event

#### Scenario: Viewer size and controls
- **WHEN** the owner uses the phone browser menu, minimizes the viewer or leaves the maximized view with Escape
- **THEN** those operations keep the same page connected and the original chat draft intact

#### Scenario: A viewer attaches in the desktop workspace
- **WHEN** a chat opens or returns to a live desktop browser
- **THEN** the viewer requests one access grant in its final location

#### Scenario: Another chat or an unrelated update
- **WHEN** an event identifies a different chat or the transcript receives unrelated text
- **THEN** the current viewer and its controller stay unchanged and no extra viewer is created

### Requirement: Distinguish tool completion from browser availability

A chat SHALL keep unavailable checks in the transcript without creating an empty window.

#### Scenario: The tool transport succeeds but no browser is shared
- **WHEN** a network read or check reports that a shared preview is unavailable
- **THEN** chat reports the failure and leaves the conversation unobstructed without discarding earlier live activity

#### Scenario: A page reports an unavailable item
- **WHEN** extracted page content contains an availability field
- **THEN** chat preserves the tool's successful result and the current browser

#### Scenario: The owner restarts a stopped project browser
- **WHEN** the owner selects Restart browser and there is no saved address
- **THEN** chat requests a project restart and displays the returned viewer with its current controller

#### Scenario: A browser has actually stopped
- **WHEN** a known project browser stops or a public browser expires
- **THEN** chat retains the existing project recovery controls where appropriate and never restores a public page without approval
