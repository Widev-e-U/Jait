## ADDED Requirements

### Requirement: Pause unchanged unsuccessful completion retries

The Rust gateway SHALL pause automatic continuation after two unsuccessful completion reviews of the same stable, authorized gateway-local source and equivalent evidence for one goal. It SHALL preserve the rejection or uncertainty and the user’s ability to resume. An accepted review SHALL remain necessary for completion.

#### Scenario: An unsuccessful completion repeats

- **WHEN** a completion review is unsuccessful and the next unsuccessful completion review compares the same authorized source and evidence
- **THEN** the gateway records a pause and the reason under the current goal revision
- **AND** automatic continuation stops without completing the goal

#### Scenario: Source or evidence changes

- **WHEN** the current completion review uses materially changed source, evidence or tracked verification results
- **THEN** the gateway evaluates it normally without carrying the preceding attempt into the new retry sequence

#### Scenario: Source cannot be compared

- **WHEN** the workspace is remote, unavailable, outside the user's authorized scope, or changes during review
- **THEN** the gateway preserves the review outcome without inferring an unchanged retry or exposing source contents

#### Scenario: The goal or access changes during review

- **WHEN** the owner pauses, replaces or updates the goal, or a request loses authority before commit
- **THEN** the stale review cannot change the current goal or its retry metadata

#### Scenario: The user resumes or verification succeeds

- **WHEN** the owner explicitly resumes the goal or a new completion review succeeds
- **THEN** the previous unsuccessful retry state is cleared
- **AND** only an accepted review marks the goal complete
