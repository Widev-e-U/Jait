## ADDED Requirements
### Requirement: Forward gaze
All ten persona portraits SHALL face the viewer.
#### Scenario: An agent rests or works
- **WHEN** a portrait is visible
- **THEN** its eyes face forward and a blink preserves the head position
#### Scenario: Only the shared artwork changes
- **WHEN** a full local Rust deploy compares a changed portrait or blink frame against the prior release
- **THEN** it SHALL rebuild the web UI
