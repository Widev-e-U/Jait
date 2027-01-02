## ADDED Requirements

### Requirement: Assessment history reads are private and read-only

The Rust gateway SHALL treat GET and HEAD on assessment history and detail as authenticated reads, prevent storage of their responses and require POST to start an assessment.

#### Scenario: An operator requests history headers

- **GIVEN** a signed-in operator with one stored result and no authorized scopes
- **WHEN** the operator requests the history headers with or without a JSON body
- **THEN** the gateway returns the GET status and a private, no-store policy with no body
- **AND** the stored result remains unchanged and no assessment is created

#### Scenario: A different user requests the saved result

- **WHEN** another operator requests history and the individual result
- **THEN** their history is empty and the individual result is hidden with a not-found response
- **AND** both methods prevent storage of successful replies and errors

#### Scenario: An anonymous client requests a read

- **WHEN** the client requests the history or detail using GET or HEAD
- **THEN** the gateway retains the authentication error and prevents storage

#### Scenario: A caller uses the start action without a scope

- **WHEN** the owner posts an empty JSON object to the collection
- **THEN** the gateway retains the missing-scope error and leaves stored history unchanged
