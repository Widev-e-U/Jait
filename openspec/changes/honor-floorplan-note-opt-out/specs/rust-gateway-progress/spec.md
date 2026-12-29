## ADDED Requirements

### Requirement: Honor the Floorplan Claude note opt-out before legacy edits

The Rust gateway SHALL check the explicit Floorplan opt-out marker in the project's Claude local note before enabling note writes during map builds and source-backed refreshes. An opt-out SHALL prevent edits to the local note and both legacy note files.

#### Scenario: An opted-out Claude project has two legacy notes

- **WHEN** a Claude project requests a build or refresh and its local note contains `<!-- floorplan:off -->`
- **THEN** a successful run builds the graph and page, preserves all three notes byte for byte, and reports `skipped (opted out)`

#### Scenario: The local note path is unsafe to read

- **WHEN** the local note cannot be read through the authorized project because it is a link or other unsupported file
- **THEN** the gateway suppresses the note step for that run and does not follow the path to read or edit the note

#### Scenario: Existing opt-in or another builder mode applies

- **WHEN** a regular Claude build opts in without an opt-out marker, or the builder runs in blueprint, unattended, or Codex mode
- **THEN** the existing mode's note behavior and report are preserved
