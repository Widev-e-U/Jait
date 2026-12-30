## ADDED Requirements

### Requirement: Matrix review source hashing uses bounded memory

The matrix review audit SHALL compute a reviewed source file's fingerprint with a fixed-size read buffer while retaining its guarded file checks.

#### Scenario: An audited source is larger than the read buffer

- **WHEN** the audit checks a regular source file larger than the read buffer
- **THEN** it hashes every byte and reports the same current or stale result
- **AND** the source read buffer does not grow with the size of the file
