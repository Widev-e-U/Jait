## ADDED Requirements

### Requirement: Discover known machines without contacting them
An authorized chat SHALL be able to read a bounded inventory using the same machine facts as Network. This read SHALL NOT probe, authenticate, deploy, start a process on a device or grant permission.

#### Scenario: An empty desktop list leaves a server visible
- **WHEN** a user asks "Which of my machines can you access?" or "Can we activate Wake-on-LAN on all my devices?" with no connected desktops and a saved host
- **THEN** discovery offers the inventory, which distinguishes the gateway, paired devices, known hosts and the source and age of any access evidence
- **AND** the narrower desktop query can still return no desktops

#### Scenario: Evidence expires or access changes
- **WHEN** only an open port, an old observation, a failed operation, an expired login or an offline device remains
- **THEN** Jait does not present it as current permission or a verified login
- **AND** the result does not equate control of a guest with control of its physical host

#### Scenario: A second user or a restricted caller asks
- **WHEN** a user requests another owner's data or a restricted turn lacks the inventory action
- **THEN** lookup excludes the other owner's data and cannot grant access through a guessed name or nested call

### Requirement: Describe the actions that can actually be requested
Discovery SHALL use the active caller's permitted bindings and SHALL distinguish unavailable tools from connection status and page navigation.

#### Scenario: No action is mounted
- **WHEN** a feature declares tools but none can be called in the current context
- **THEN** the feature does not claim an available action and recommends no missing tools

#### Scenario: Filter tools by a reported category
- **WHEN** an authorized caller filters the tool list by a category it reports, including network or skills
- **THEN** the filter accepts that category and returns only matching tools visible to this caller
- **AND** an unknown category yields an empty list and a disabled action stays hidden

#### Scenario: A direct binding exists
- **WHEN** a permitted action is exposed under a provider name or outside the script executor
- **THEN** the catalog describes its actual route without enabling extra execution paths
- **AND** disabling or narrowing the action removes the recommendation

### Requirement: Discover permitted installed skills
The gateway SHALL use the live skill source and current execution scope for on-demand skill lookup.

#### Scenario: Read a matching skill
- **WHEN** an authorized chat searches for an installed workflow or asks about its machines in English or German
- **THEN** the exact enabled workflow can be found and its instructions can be read by ID

#### Scenario: A skill is unavailable
- **WHEN** a skill is disabled, manual-only, outside the permitted sources or outside a worker's pins
- **THEN** the model cannot use an explicit read or a path as a way around the restriction

### Requirement: Show the same capabilities in the catalog
The displayed catalog SHALL keep workflow and tool names consistent with chat and show limitations without exposing private data.

#### Scenario: An action is absent
- **WHEN** a result has a partial or unavailable tool set
- **THEN** the card explains that limitation in plain language and keeps its authorized navigation usable
- **AND** results for the same destination share one button

#### Scenario: A workflow and its tools share a branch
- **WHEN** the installed skills and terminal tools are registered
- **THEN** the visual catalog places skill lookup and installed skills under one branch and resolves the local terminal name
