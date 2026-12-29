## ADDED Requirements

### Requirement: Bounded global instruction decoding

The Rust gateway SHALL bound retained input and output memory independently of the size of the selected owner instruction file while preserving the reference text and existing access checks.

#### Scenario: An oversized file ends in whitespace
- **WHEN** a caller loads a file containing a short instruction followed by megabytes of JavaScript whitespace
- **THEN** the loader returns only the instruction without a truncation marker or a file-sized allocation

#### Scenario: Significant text crosses the limit
- **WHEN** trimmed text exceeds 12,000 UTF-16 units
- **THEN** the result contains exactly those first 12,000 units and the existing truncation marker, even when the last unit is a high surrogate

#### Scenario: A read divides a UTF-8 sequence
- **WHEN** reads split valid or malformed UTF-8, including an incomplete sequence at end of file
- **THEN** the output matches whole-input lossy decoding followed by JavaScript trimming and slicing

#### Scenario: A late read fails
- **WHEN** the file becomes unreadable after the output limit is reached
- **THEN** the loader returns no instructions and does not expose a partial prompt
