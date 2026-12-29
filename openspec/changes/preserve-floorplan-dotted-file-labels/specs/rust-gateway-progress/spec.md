## ADDED Requirements

### Requirement: Preserve meaningful dotted file labels in managed Floorplan builds

The managed Linux Rust gateway SHALL retain meaningful dotted filename components when generating fallback labels for simple unnamed source files during build and source-backed refresh. It SHALL honor authored labels, preserve graph identities and the canonical inputs used by the builder, and apply the existing authorized project scope.

#### Scenario: An authenticated build or source-backed refresh has distinct dotted filenames

- **WHEN** an authorized project builds or refreshes a map with unnamed files such as `src/invoice.create.ts` and `src/invoice.cancel.ts`
- **THEN** the graph and page use distinct fallback labels that preserve the meaningful filename components, and the graph keeps the existing file paths, ownership and relationships

#### Scenario: A file has an authored label

- **WHEN** a scoped build uses a description with an authored label for an eligible file
- **THEN** the authored label appears in the graph and page, and the label-preparation stage preserves the canonical scan, architecture and description bytes

#### Scenario: The alternate input cannot be safely prepared

- **WHEN** the scan is outside the accepted input shape or the gateway cannot prepare a private alternate scan inside the authorized scope
- **THEN** the gateway uses the existing builder behavior and path checks, without creating an alternate input at a project-controlled path
