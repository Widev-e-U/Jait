## ADDED Requirements

### Requirement: Floorplan export policy recognizes inline scripts
The native Floorplan exporter SHALL build its script hash allowlist from inline HTML script elements.

#### Scenario: HTML text resembles a script element
- **WHEN** a Floorplan page contains script-shaped text in comments, titles, styles, text areas or a similarly named element
- **THEN** the export policy hashes the actual inline script elements in document order

#### Scenario: A page refers to an external script
- **WHEN** a Floorplan page contains a script element with a source attribute
- **THEN** the export policy omits a hash for that element and retains the offline network policy

#### Scenario: Inline script text repeats
- **WHEN** identical inline scripts occur more than once or use different line endings
- **THEN** the policy includes one hash for the browser-normalized text and preserves the page content

#### Scenario: An inline script has a quoted attribute
- **WHEN** a quoted attribute before an inline script contains a greater-than sign
- **THEN** the policy hashes the script body with the attribute text excluded
