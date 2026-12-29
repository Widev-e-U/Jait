## ADDED Requirements

### Requirement: Check inferred Fetch links against verified request arguments

Managed Rust Floorplan builds and source-backed refreshes SHALL omit an inferred HTTP link when verified JavaScript or TypeScript source uniquely attributes its static path to the direct string body option of a supported Fetch call.

#### Scenario: An existing route path appears in the request body

- **WHEN** a single, matching Fetch call sends a request to one static URL and carries a different static route path as its body
- **THEN** the builder input omits the inferred link attributed only to the body
- **AND** the resulting graph retains the link for the requested URL, the route declarations, and other genuine links
- **AND** the saved scan and authored files remain intact

#### Scenario: The caller may also request the same route

- **WHEN** another call on the same line or elsewhere in the caller could account for the same inferred route link, or the attribution is ambiguous
- **THEN** the gateway preserves the link

#### Scenario: The caller source has changed since the scan

- **WHEN** the current caller source differs from the saved scan
- **THEN** the gateway preserves the link from that scan
- **AND** a later source-backed refresh checks its new scan against the current caller source
