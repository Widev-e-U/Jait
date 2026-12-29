## ADDED Requirements

### Requirement: Link explicit Fetch methods to proven Express all-method routes

Managed Linux Floorplan builds and source-backed refreshes SHALL show an exact HTTP link from an explicit literal Fetch method to a uniquely recorded Express `app.all` route when scoped source evidence supports the missing link.

#### Scenario: An explicit method reaches the all-method route

- **WHEN** an awaited Fetch statement specifies a literal supported method and a literal root-relative path
- **AND** the current bundled scan and source identify one exact ordinary Express `app.all` destination
- **THEN** the built graph includes the HTTP link with the recorded route label and source attribution
- **AND** existing HTTP links, authored source, and the saved scan are preserved

#### Scenario: Existing or uncertain matches retain the scan result

- **WHEN** a match already exists, the destination is ambiguous, a source is stale, or the statement or route is outside the supported form
- **THEN** the build uses the existing recorded result for that call
