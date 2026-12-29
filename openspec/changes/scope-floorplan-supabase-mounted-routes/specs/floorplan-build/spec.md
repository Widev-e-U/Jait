## ADDED Requirements

### Requirement: Scope confirmed Supabase Edge Function routes in managed Floorplan graphs

The managed Linux Floorplan builder SHALL project an eligible Supabase Edge Function entry file's routes within its confirmed mount when the scan supplies a mounted router route from that same file. It SHALL preserve the existing authorized scope and use only a private alternate scan for this correction.

#### Scenario: An entry contains mounted and out-of-mount declarations

- **WHEN** an authorized build or source-backed refresh receives both mounted and out-of-mount declarations attributed to an eligible entry file
- **THEN** the graph retains the mounted declarations and omits the out-of-mount declarations from that file
- **AND** the mount comparison uses path segment boundaries, including when a sibling function shares the name prefix

#### Scenario: A call is attributed to an omitted declaration

- **WHEN** the scan unambiguously attributes an inferred HTTP call to an omitted route
- **THEN** the graph omits that call link and retains other calls and their correct route associations

#### Scenario: No same-entry mounted router route establishes the boundary

- **WHEN** the scan provides only direct-function fallback, sibling or imported-file evidence, an unsupported entry, or no usable alternate scan
- **THEN** the existing route and build behavior applies to those observations

#### Scenario: Build preparation uses a private alternate scan

- **WHEN** the gateway prepares the correction for a managed build
- **THEN** the canonical scan and authored inputs remain byte-for-byte identical through preparation
- **AND** the graph retains unrelated route observations and other file, node and screen records
