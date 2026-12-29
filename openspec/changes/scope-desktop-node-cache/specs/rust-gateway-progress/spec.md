## ADDED Requirements

### Requirement: Scope the managed desktop Node cache to its exact state directory

The Linux desktop gateway SHALL give managed Floorplan Node children a default compile cache beneath the exact authorized private state directory when it can open the cache safely.

#### Scenario: An authorized state directory ends in a space

- **WHEN** the desktop gateway opens a private state directory with a trailing space in its name
- **AND** Node caching is enabled with no configured cache override
- **THEN** the managed Floorplan child uses a cache beneath that exact directory
- **AND** the similarly named sibling directory is untouched

#### Scenario: The operator configured another cache setting

- **WHEN** the desktop gateway inherits a nonempty Node cache location or a Node cache-disable setting
- **THEN** the managed child keeps that setting and the gateway skips the default cache setup

#### Scenario: The default cache cannot be opened within scope

- **WHEN** the state root or cache directory fails the scoped open or ownership checks
- **THEN** the managed child starts with the existing launch configuration
