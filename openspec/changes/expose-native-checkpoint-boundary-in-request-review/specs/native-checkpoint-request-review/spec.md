## ADDED Requirements

### Requirement: Show the verified boundary for a native conversation checkpoint

The Rust gateway SHALL report a native conversation checkpoint in owner-scoped request diagnostics when the prepared request includes a checkpoint with a verified same-chat history boundary. The entry SHALL identify the first retained message, the reason for using a summary and its estimated token contribution. It SHALL state when the included checkpoint text was further shortened for context.

#### Scenario: An accepted native checkpoint contributes to a request

- **GIVEN** a native request uses a newly generated or replayed checkpoint with a verified first retained message
- **WHEN** the current owner reviews the request attempt
- **THEN** the gateway identifies the checkpoint and the same-chat message where verbatim history resumes
- **AND** it shows the estimated tokens for the included checkpoint and whether request sizing shortened it

#### Scenario: A notice or unverified checkpoint has no reference

- **WHEN** a prepared request includes an omission notice or no accepted checkpoint with a verified boundary
- **THEN** the diagnostics contain no checkpoint source reference

#### Scenario: A caller uses a restricted view

- **WHEN** a foreign account asks for the review or receives shared chat frames
- **THEN** the gateway returns no checkpoint source diagnostics through that view
