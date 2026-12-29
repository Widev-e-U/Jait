## ADDED Requirements

### Requirement: Reject duplicate planned file identities during Floorplan refresh

The Rust gateway SHALL reject a Floorplan blueprint refresh when two planned file paths resolve to the same sequence of relative path segments after ignoring empty and current-directory segments. It SHALL preserve the converter's path spellings when the plan has distinct file identities.

#### Scenario: Two path spellings identify the same file

- **WHEN** a saved blueprint lists a path twice using different separator runs or current-directory segments
- **THEN** refresh reports a duplicate file and preserves the existing scan cache, graph and page

#### Scenario: Distinct planned files use an alternate spelling

- **WHEN** a saved blueprint uses those segments but its planned file identities are distinct
- **THEN** refresh succeeds and the converted scan preserves the accepted spelling
