## ADDED Requirements

### Requirement: Messenger stays in app navigation

Jait SHALL show a single Messenger entry in mobile and desktop app navigation regardless of Matrix session state, respecting the saved page order. Messenger access SHALL continue to use existing sign-in and permission checks.

#### Scenario: Opening Messenger without a Matrix session

- **WHEN** a signed-in Jait user opens the mobile menu or desktop sidebar while the session is unknown or absent
- **THEN** Messenger is available and selecting it opens the Messenger page
- **AND** the page shows Matrix setup when loading finishes without a session

#### Scenario: Saved order and connection changes

- **WHEN** the user's saved navigation order includes Messenger and the user connects or disconnects Matrix
- **THEN** Messenger retains its position and appears only once
- **AND** disconnected Email and Calendar entries remain subject to their existing visibility rules
