## ADDED Requirements

### Requirement: Independent inert workspace fixture results

The test-only inert workspace provider SHALL return independent placeholder
locations and scope results across callers.

#### Scenario: Another caller modifies a previous result

- **WHEN** a caller modifies a returned location and its scope vectors
- **THEN** a subsequent caller receives the original inert location and empty scope vectors
- **AND** integration reports no merge
