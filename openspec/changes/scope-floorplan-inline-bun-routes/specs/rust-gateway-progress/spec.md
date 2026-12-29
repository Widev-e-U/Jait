## ADDED Requirements

### Requirement: Scope inline Bun.serve route tables in managed Floorplan builds

Managed Rust Floorplan builds and source-backed refreshes SHALL suppress a uniquely matched bundled route-table declaration when scoped source proves it is outside an inline Bun.serve routes property. They SHALL preserve actual route declarations, independent outbound calls and canonical inputs.

#### Scenario: An inline server shares a file with preview or nested route data

- **WHEN** a bounded source file defines literal paths in the immediate routes property of Bun.serve and in unrelated or nested route objects
- **THEN** the managed graph keeps the server paths, static responses and explicit routes and omits the uniquely matched unrelated declarations

#### Scenario: The scanner cannot attribute a route to an inline table

- **WHEN** source provenance, the server argument, the route declaration or an inferred call association is ambiguous
- **THEN** the gateway preserves the existing scan behavior for the affected rows and keeps the canonical inputs intact
