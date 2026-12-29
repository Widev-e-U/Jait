## ADDED Requirements

### Requirement: Search returns only current source excerpts

The Rust gateway SHALL exclude full-text matches whose source identity or indexed text disagrees with the current authorized message or Thread activity. It SHALL apply this constraint before selecting limited results and preserve the existing caller restrictions and ordering of eligible results.

#### Scenario: An indexed message is out of date

- **WHEN** an authorized search matches a prior body that the current message no longer contains
- **THEN** the tool returns neither the match nor the superseded excerpt in its message or data
- **AND** a valid lower-ranked result remains eligible under a one-result limit

#### Scenario: A Thread activity changes

- **WHEN** an activity index references a different Thread or an obsolete summary or payload
- **THEN** the result is omitted even for an explicit lookup
- **AND** current activity with absent, empty or nonempty payload remains searchable using the stored projection

#### Scenario: A consistent entry remains governed by permissions

- **WHEN** a caller searches a synchronized index with current and foreign entries
- **THEN** preserve authorized project preference, source selection, display snippets and existing limits
- **AND** no foreign record becomes available
