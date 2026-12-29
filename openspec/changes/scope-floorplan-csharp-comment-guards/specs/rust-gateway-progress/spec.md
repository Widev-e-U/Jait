## ADDED Requirements

### Requirement: Check C# inline sign-in findings against the matched declaration

Managed Rust Floorplan builds and source-backed refreshes SHALL re-evaluate comment-only inline findings for directly attributed, single-line ASP.NET method-group routes from a verified scoped source file.

#### Scenario: An authentication check appears in a trailing comment

- **WHEN** a single, matching method-group declaration contains no inline authorization logic and the scan marks it inline-checked
- **THEN** the gateway removes the unsupported inline finding in the builder input
- **AND** the builder evaluates its remaining endpoint authorization evidence

#### Scenario: Evidence is protected or ambiguous

- **WHEN** the declaration uses explicit authorization, the route or finding is ambiguous, or the source differs from the scan
- **THEN** the gateway preserves the existing finding and canonical inputs
