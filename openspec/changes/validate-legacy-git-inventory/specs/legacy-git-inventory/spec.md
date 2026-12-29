## ADDED Requirements

### Requirement: Legacy inventory validates device output

The gateway SHALL accept only rows with Git status columns, a nonempty branch name immediately following those columns and a lowercase hexadecimal commit ID of 7 to 64 characters. It SHALL skip worktrees without a path.

#### Scenario: An older paired device returns mixed rows

- **WHEN** an authorized device returns valid normal, current and linked branches with aligned or Unicode separators alongside malformed status columns, padded names, uppercase IDs or symbolic aliases
- **THEN** the gateway SHALL return only valid local and remote branches in their original order

#### Scenario: Empty worktree followed by a valid entry

- **WHEN** an empty path precedes a real worktree in the legacy response
- **THEN** the gateway SHALL omit the empty path and preserve the real worktree and its flags
