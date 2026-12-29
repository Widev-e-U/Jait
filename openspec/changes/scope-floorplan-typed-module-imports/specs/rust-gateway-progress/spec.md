## ADDED Requirements

### Requirement: Preserve the module kind of proven Floorplan imports

Managed Linux Floorplan builds and source-backed refreshes SHALL use the matching .mts or .cts source for a proven plain-script sibling .mjs or .cjs import when the verified bundled scan links to the generic .ts sibling.

#### Scenario: CommonJS and ESM sources have matching typed siblings

- **WHEN** an exact .cts or .mts input has one static named sibling import and its scoped typed sibling is recorded and current
- **AND** the corresponding runtime file is absent
- **THEN** the built import link uses the corresponding .cts or .mts source
- **AND** the canonical scan and authored source are preserved

#### Scenario: The input cannot support a correction

- **WHEN** the runtime file exists, the typed sibling is missing, a source changed after scan, or the importer or edge is ambiguous
- **THEN** the build preserves the recorded link
