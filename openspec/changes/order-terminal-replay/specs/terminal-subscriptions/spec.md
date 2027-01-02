## ADDED Requirements

### Requirement: Preserve terminal replay ordering

The gateway SHALL deliver the authorized subscription receipt before any replay, followed by any saved exit. A size-control notification or newly pumped output SHALL NOT overtake this initial sequence.

#### Scenario: The first interactive viewer subscribes

- **WHEN** an authorized client subscribes to a terminal with buffered output
- **THEN** the receipt is followed by the bounded replay before the new size leader is announced

#### Scenario: The terminal already closed

- **WHEN** a terminal has a final buffered tail and a saved exit
- **THEN** the tail precedes the exit and the size notification cannot split the sequence

#### Scenario: The buffer is empty

- **WHEN** the admitted viewer becomes size leader without any buffered output
- **THEN** the viewer receives the receipt and size notification without a fabricated replay

#### Scenario: Terminal access is denied

- **WHEN** a foreign or revoked client requests the terminal
- **THEN** no replay, exit, size information or live output reaches that client
