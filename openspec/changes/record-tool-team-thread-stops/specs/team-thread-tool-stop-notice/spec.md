## ADDED Requirements

### Requirement: Record authorized tool stops in the delegated assignment's conversation

The Rust gateway SHALL commit a passive team-room notice with an authorized stop through the mounted Thread control tool when it cancels delegated work. It SHALL preserve the existing stop response, scope, cancellation and late-result guards.

#### Scenario: An authorized tool call stops delegated work

- **GIVEN** a Thread has running or queued deliveries with a valid authorized room assignment
- **WHEN** an authorized `thread.control` call stops the Thread
- **THEN** the gateway records one passive notice linked to the assignment in the same commit that cancels the deliveries
- **AND** authorized room history contains the fact of the stop without disclosing private Thread content or attributing it to a direct owner action
- **AND** no new delivery is created and unrelated work stays eligible

#### Scenario: The tool stop is refused or cannot commit

- **WHEN** consent or ownership is denied, the call is cancelled before a local stop commits, the Thread binding changes, the provider stop fails or the local write fails
- **THEN** the gateway writes neither a room notice nor a local delivery cancellation

#### Scenario: A stop tool call is repeated

- **WHEN** the caller repeats the stop without new pending work
- **THEN** the existing stop response applies and no additional notice is written
