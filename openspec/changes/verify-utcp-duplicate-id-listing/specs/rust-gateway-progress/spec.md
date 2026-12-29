## ADDED Requirements
### Requirement: UTCP listing requires a unique saved manual ID
Authenticated UTCP listing SHALL omit a manual whose ID occurs more than once in saved configuration.
#### Scenario: Two owners have rows with the same manual ID
- **WHEN** each owner lists manuals and the saved rows share an ID
- **THEN** neither owner sees the shared ID in either file order
- **AND** each owner sees their own uniquely identified manual
- **AND** listing leaves the saved configuration byte-for-byte unchanged
