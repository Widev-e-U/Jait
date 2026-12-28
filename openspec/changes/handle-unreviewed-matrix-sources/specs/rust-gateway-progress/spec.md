## ADDED Requirements

### Requirement: Matrix displays unreviewed source entries

The migration matrix SHALL render a live reference with an unreviewed ledger entry in source coverage and in the translation map.

#### Scenario: An unreviewed reference is present

- **WHEN** a ledger-listed source is unreviewed
- **THEN** the matrix includes it in the unreviewed count and gives its square an in-progress status
- **AND** the source cannot earn green credit while its ledger status is unreviewed
