## ADDED Requirements

### Requirement: Retain the privacy checks for repository reads

The migration inventory SHALL require both the existing functional tests and the dedicated binary privacy checks for repository lists, strategies, plan lists and details, proposals and todos.

#### Scenario: An owner or another account reads a repository resource

- **WHEN** a signed-in reader requests the data or just the headers
- **THEN** the binary tests check the allowed data or the existing denial, and the response forbids storage
- **AND** a header request leaves the saved data unchanged

#### Scenario: A reader is signed out

- **WHEN** the reader sends GET or HEAD
- **THEN** the response retains the authentication error and prevents storage

#### Scenario: The inventory is regenerated

- **WHEN** the six additional links are checked
- **THEN** every prior mapping and both exact private exclusions remain in place
- **AND** only current comparisons with successful tests may receive credit
