## ADDED Requirements

### Requirement: Use one Web guide across the catalog

Jait Web SHALL make the same floating conversation and reveal mechanism available for every catalog page in an eligible chat. Users SHALL be able to open pages beside chat without pairing an agent.

#### Scenario: Switch between page types
- **WHEN** a person or paired guide moves between a standard page, Agents, Threads and Chat
- **THEN** the original conversation, draft and chat route survive each transition
- **AND** Threads never acquires the live chat composer

#### Scenario: Manual walkthrough
- **WHEN** a person chooses to keep chat open and opens a second page
- **THEN** they can move, pin, minimize and return without opening an agent connection

#### Scenario: Follow a page link or a keyboard shortcut
- **WHEN** a person chooses a catalog page link, a Settings tab link or a page shortcut while keeping chat open
- **THEN** the destination opens beside the current chat, with the original URL and conversation intact
- **AND** links to specific records retain their parameters and normal navigation behavior

#### Scenario: Reach guide tools through the sidebar
- **WHEN** the person closes the workspace tools menu with Escape or expands the sidebar
- **THEN** focus returns to the menu trigger on Escape and the existing icons keep their vertical positions during expansion

#### Scenario: A new page ships
- **WHEN** a Web page joins the catalog
- **THEN** the type or coverage checks require targets on that page and the same guide controls

### Requirement: Restrict guidance to deliberate operations

The guide SHALL use stable, page-scoped controls. It SHALL distinguish revealing a control from performing a registered navigation action and report only safe state.

#### Scenario: Reveal a field
- **WHEN** the guide shows a search field or a compose button
- **THEN** the cue and accessible explanation identify that control without focus, submission or disclosure of its value
- **AND** activation fails unless a navigation operation was explicitly provided

#### Scenario: Point to Messenger search
- **WHEN** the guide shows Messenger search on a phone or desktop
- **THEN** one outline follows all four edges of the search bar, including its icon and excluding neighboring service controls
- **AND** the guide leaves keyboard focus, the query and the toolbar layout unchanged

#### Scenario: Focus the search field directly
- **WHEN** a person taps or tabs into the Messenger search bar without agent guidance
- **THEN** the focus outline fits within all four edges of the same bar and remains visible while clearing the query

#### Scenario: Control is unavailable
- **WHEN** a requested control is missing, ambiguous, obscured, disabled or unregistered
- **THEN** no action runs, no stale cue remains and the client reports the problem

#### Scenario: Visit a connected page
- **WHEN** the guide opens Messenger, Agents, Todo or Settings
- **THEN** the walkthrough does not mark a conversation read, migrate agents, steal focus or overwrite the user's saved view

### Requirement: Protect work during guided navigation

The guide SHALL respect takeover and pinning, preserve unfinished work and avoid covering its target or a decision.

#### Scenario: Page is edited
- **WHEN** a person types on a guided page and the agent tries to navigate or disconnects
- **THEN** the page and its input stay available until the person decides to leave

#### Scenario: The user intervenes
- **WHEN** the user pauses, takes over or encounters an approval
- **THEN** the guide clears its cue and cannot finish a pending move or perform another action without renewed authorization

#### Scenario: Narrow display or reduced motion
- **WHEN** there is too little space beside a target or the user requests less motion
- **THEN** the guide keeps controls reachable, respects pins and offers a compact layout
- **AND** reduced motion avoids travel and scaling
