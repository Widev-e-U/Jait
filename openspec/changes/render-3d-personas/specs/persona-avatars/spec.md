## ADDED Requirements
### Requirement: Consistent dimensional personas
Jait SHALL use the same rendered 3D identity for each saved persona throughout the app.
#### Scenario: An existing agent appears on multiple surfaces
- **WHEN** a named or legacy avatar is shown in a profile, team, chat, mention or native view
- **THEN** the matching portrait appears without changing the saved value or losing the plain chat fallback
#### Scenario: An agent starts work
- **WHEN** the running state changes
- **THEN** the existing work indicator and optional badge reflect it, and reduced motion disables decorative movement
