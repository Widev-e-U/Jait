## ADDED Requirements

### Requirement: Preserve saved agent bindings on thread updates
The Rust gateway SHALL reject an update that clears the creator profile or moves the thread outside the stored project without applying any fields from that update.

#### Scenario: An owner updates a creator-bound thread
- **WHEN** the owner changes only the title with the original profile and canonical project intact
- **THEN** the gateway saves the title

#### Scenario: A combined update breaks the binding
- **WHEN** the owner combines a title edit with a cleared profile or a sibling project directory
- **THEN** the gateway returns HTTP 403 and preserves the title, profile and working directory

### Requirement: Recheck the saved workspace at admission
The Rust gateway SHALL refuse edits and starts when a saved creator root resolves outside its recorded directory.

#### Scenario: An existing workspace becomes a link to a sibling
- **WHEN** a private fixture replaces the recorded directory with a symlink to its sibling
- **THEN** a title update returns HTTP 403 and a start returns HTTP 404 before dispatch
- **AND** the stored title, working directory and thread status remain unchanged
