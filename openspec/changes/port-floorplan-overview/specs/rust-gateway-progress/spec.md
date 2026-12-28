## ADDED Requirements

### Requirement: Native scoped Floorplan overview

The Rust Floorplan query service SHALL return the bundled command's overview for a supported graph read through the authorized project directory.

#### Scenario: An ordinary built graph is queried

- **WHEN** a caller requests overview with no extra arguments and the graph is a valid, bounded generated graph
- **THEN** Rust returns the same ordered one-space JSON including project, systems, flows, counts and optional recent work without starting Node

#### Scenario: The bundled command is needed

- **WHEN** a query has extra arguments, uses another command or the overview cannot be represented within the native bounds
- **THEN** the bundled command receives the same scoped graph from byte zero with its original command and arguments

#### Scenario: The project graph cannot be opened within scope

- **WHEN** the graph is missing or resolves outside the authorized project
- **THEN** the query returns the existing empty result and does not start Node
