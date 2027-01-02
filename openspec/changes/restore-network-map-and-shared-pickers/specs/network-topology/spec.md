## ADDED Requirements

### Requirement: Populate the network map

The authenticated topology SHALL show the local gateway, the user's paired devices, known hosts and available resources without initiating network probes.

#### Scenario: Gateway and saved discoveries

- **WHEN** the Rust gateway supplies local metadata and saved hosts
- **THEN** the map includes the gateway and appropriate saved discoveries, excluding local and container addresses
- **AND** another user cannot see private devices, SSH evidence or owner-only legacy discoveries

#### Scenario: Discovery and refresh

- **WHEN** someone selects discovery or rescan
- **THEN** they can use the existing authorized service inventory and return to the refreshed graph
- **AND** the app never submits an unscoped deep scan

### Requirement: Distinguish access and observations

The graph SHALL show how Jait can use a machine and distinguish positive evidence from unverified or unavailable access.

#### Scenario: Access changes

- **WHEN** a connected, permitted device disconnects or loses permission
- **THEN** its access label and link reflect the change on refresh, including in an open detail view

#### Scenario: SSH and announcements

- **WHEN** a host has an open SSH port or an announced agent
- **THEN** discovery alone does not count as authenticated access
- **AND** a recent successful SSH operation is labelled as dated evidence for that user and target

#### Scenario: An enrolled machine was recently checked

- **WHEN** a private SSH machine has a successful health result within its freshness window and its owner and project still have permission
- **THEN** the map can show when that SSH check succeeded, without starting another check or sharing a login, host key or project details
- **AND** a paused, failed, expired or superseded result cannot establish access

### Requirement: Inspect real relationships at different sizes

The Network page SHALL render an interactive graph with labeled links or endpoints and accessible resource inspection.

#### Scenario: Large inventory

- **WHEN** many containers share a gateway
- **THEN** machines stay visible, containers can be inspected individually by name and users can fit or zoom the graph on desktop and mobile

#### Scenario: Missing metadata

- **WHEN** a parent, gateway or Docker inventory is missing
- **THEN** available nodes remain inspectable without dangling connections or false counts

### Requirement: Filter and restore the map

The map SHALL provide keyboard-accessible access counts and a visible zoom reset.

#### Scenario: Focus on one category

- **WHEN** a user presses a category count
- **THEN** only matching machines and the gateway remain, and the original counts stay available
- **AND** pressing it again restores all nodes

#### Scenario: Restore zoom

- **WHEN** the user resets after zooming or panning
- **THEN** the map centers the selected node or gateway at 100% and preserves the filter

#### Scenario: Reset a large map with reduced motion

- **WHEN** a user fits a large filtered graph with reduced motion enabled and presses Reset once
- **THEN** the gateway or selected machine is visible at 100% and the filter stays active
