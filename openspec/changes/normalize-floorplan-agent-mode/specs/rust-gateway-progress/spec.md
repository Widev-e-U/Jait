## ADDED Requirements

### Requirement: Honor recognized configured Floorplan agent selections

The Rust gateway SHALL treat a configured Floorplan agent selection that differs from `claude`, `codex`, or `none` only in case or surrounding whitespace as that canonical selection during map builds and refreshes. It SHALL retain the existing fallback for an absent or unrecognized value and preserve the existing note protections.

#### Scenario: An explicit Codex or no-agent value has surrounding whitespace

- **WHEN** an authenticated project with both legacy Claude notes requests a build or refresh with a padded Codex or no-agent configuration
- **THEN** the gateway builds the graph and page with the selected canonical agent, and both legacy notes and the local Claude note remain untouched

#### Scenario: A configured Claude value has surrounding whitespace

- **WHEN** a managed build or refresh uses a padded or mixed-case Claude selection
- **THEN** the gateway uses the canonical Claude mode and honors the existing project note opt-out and local note write rules

#### Scenario: An unattended or blueprint build selects a recognized agent

- **WHEN** an unattended or blueprint build uses a padded or canonical recognized agent selection
- **THEN** the gateway uses that selection and preserves the existing protection against writes to the project's Claude notes

#### Scenario: An agent selection is unavailable

- **WHEN** the configured value is absent, blank, or unrecognized
- **THEN** the gateway retains the bundled builder's existing agent detection and note rules
