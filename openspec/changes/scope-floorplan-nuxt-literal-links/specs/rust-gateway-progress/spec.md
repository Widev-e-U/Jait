## ADDED Requirements

### Requirement: Scope inferred Nuxt calls to matching plain script code

Managed Linux Floorplan builds and source-backed refreshes SHALL omit a uniquely inferred Nuxt import link when the verified plain JavaScript or TypeScript source contains only a quoted call lookalike for the link's single name.

#### Scenario: A composable name appears in sample text

- **WHEN** the bundled scanner infers a Nuxt link from a quoted call lookalike in a plain script
- **THEN** the gateway omits the uniquely matched link from the built graph
- **AND** the canonical scan and authored source are preserved

#### Scenario: A composable is called or imported

- **WHEN** the source contains a genuine call, an explicit import, or an import merged with inference
- **THEN** the corresponding graph link is preserved

#### Scenario: The scanner or source evidence is ambiguous

- **WHEN** the source snapshot changed after scan, the scanner implementation differs, or the source uses unsupported syntax
- **THEN** the gateway preserves the existing link
