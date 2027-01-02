## ADDED Requirements

### Requirement: Resolve the local runtime only in the plugin fixture

The matrix runner SHALL make the pinned image's Node available for the isolated plugin lifecycle case without exposing the launcher to other cases.

#### Scenario: Explicit enable runs plugin setup

- **WHEN** the original lifecycle case enables its local plugin with the process environment cleared
- **THEN** the gateway can invoke the image's Node, the real setup writes its marker, and scan alone does not write that marker

#### Scenario: The launcher has changed

- **WHEN** the prepared launcher or source bytes no longer match their recorded digest
- **THEN** the runner refuses the case before starting the container

#### Scenario: Another case runs

- **WHEN** any other case in the suite or the same test name in another suite is selected
- **THEN** its container receives no plugin launcher and retains the standard offline restrictions
