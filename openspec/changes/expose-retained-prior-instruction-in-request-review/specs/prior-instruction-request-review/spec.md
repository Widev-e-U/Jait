## ADDED Requirements

### Requirement: Explain the retained prior instruction in native request review

The native Rust gateway SHALL report a durable reference and estimated contribution for the prior user instruction protected by native context sizing when it is included in a provider request. Owner review SHALL apply current access and retention to the reference.

#### Scenario: An earlier instruction survives request sizing

- **GIVEN** a native request retains an earlier user message as its prior instruction
- **WHEN** the provider request is made after compaction, replay or resizing
- **THEN** the owner review shows the exact saved message reference, its selection reason and an estimate for the included instruction
- **AND** the provider payload contains no review metadata

#### Scenario: A request has no verified prior instruction

- **WHEN** an earlier instruction has no verified durable identity or the context budget cannot retain the instruction
- **THEN** the gateway records no available prior instruction source for that request

#### Scenario: The original is no longer accessible

- **WHEN** the original instruction is no longer accessible in the reviewed chat
- **THEN** the owner review preserves the historical selection reason and estimate, marks the original unavailable and omits the original reference
- **AND** an unauthorized viewer receives no source reference
