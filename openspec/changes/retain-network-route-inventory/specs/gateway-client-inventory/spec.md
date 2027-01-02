## ADDED Requirements

### Requirement: Keep the network inventory independent of removed client calls

The inventory SHALL review every dynamic request at its current call site and retain registered gateway endpoints when clients stop calling them.

#### Scenario: The detail panel has no direct health request

- **WHEN** the current panel requests deployment and topology without probing a host
- **THEN** the inventory recognizes both literal endpoints and requires no obsolete health-site entry

#### Scenario: The old dynamic call returns

- **WHEN** the former NodeDetail health request or another dynamic request appears without a matching review
- **THEN** inventory verification fails and requests a new review

#### Scenario: The panel stops invoking the scan action

- **WHEN** the client has no scan action
- **THEN** the registered scan endpoint, its existing test, the other public mappings and both private exclusions stay in the inventory
