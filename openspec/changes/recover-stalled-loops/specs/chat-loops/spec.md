## ADDED Requirements

### Requirement: Recover after consecutive stalled turns
Both gateways SHALL use a local reassessment after three consecutive stalled checkpoint turns, including when model steering is off.

#### Scenario: The loop repeats work
- **WHEN** three turns report stalled work, repeat unchanged evidence and summaries, or report unchanged comparable counts without positive review
- **THEN** the next eligible continuation shall require a different approach, inspection of existing results, grouped verification where safe and a verifiable next outcome
- **AND** the prior proposal shall be context only and duplicate dispatch shall not stack guidance

#### Scenario: Progress resumes
- **WHEN** a milestone or comparable completed count advances or review confirms new work
- **THEN** the streak shall reset and ordinary continuation shall resume

#### Scenario: Several reports arrive during one turn
- **WHEN** a turn sends multiple stalled checkpoints
- **THEN** the turn shall count at most once

#### Scenario: Execution is blocked or stopped
- **WHEN** a question, execution dependency, pause, cancellation, completion or turn budget prevents continuation
- **THEN** recovery shall preserve the block and existing verification and consent rules
