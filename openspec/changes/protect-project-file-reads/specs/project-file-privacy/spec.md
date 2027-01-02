## ADDED Requirements

### Requirement: Private project file responses

The project router SHALL prevent storage of project reads and errors without changing the existing file or authorization contract.

#### Scenario: An owner reads a project

- **WHEN** the owner requests project information, a directory, file data, metadata, a backup or search results
- **THEN** the response instructs caches to keep it private and not to store it, and the authorized data remains available

#### Scenario: The request fails

- **WHEN** a caller lacks access or asks for an unavailable or disallowed path
- **THEN** the existing error response carries the same storage protection without disclosing file contents

#### Scenario: A download already specifies its policy

- **WHEN** an authorized user downloads a file
- **THEN** the response retains its single no-store header, attachment metadata and unmodified bytes

#### Scenario: HEAD and writes

- **WHEN** a client sends HEAD or edits a file
- **THEN** HEAD retains the existing status and empty body with a private cache policy and the edit keeps its existing behavior
