## ADDED Requirements
### Requirement: Desktop sidebar access
The Tauri shell SHALL keep the header fade off the left panels and allow interaction with their top rows.

#### Scenario: Search with the sidebar expanded
- **WHEN** a user clicks Search or a navigation button in the top row
- **THEN** the selected control receives the click without a title bar overlay

#### Scenario: Change the sidebar width
- **WHEN** the user resizes or collapses a sidebar
- **THEN** the gradient starts at the remaining panels' right edge and the window controls remain available
