## ADDED Requirements

### Requirement: Preserve recent user instructions during native request projection

The Rust gateway SHALL keep the most recent preceding source-backed user prompt available in authorized replay when reducing a native model request. It SHALL preserve the preceding prompt and the admitted current request in their original roles and order. The gateway SHALL apply the model capacity and current authority checks on every attempt.

#### Scenario: An older exchange competes with the prior instruction

- **GIVEN** a native chat has an authorized prior user correction and a new substantive request
- **WHEN** older history or tool results cause its request to exceed the selected budget
- **THEN** the gateway reduces other context and includes the correction before the current request in the model input
- **AND** neither original turn is rewritten

#### Scenario: A provider rejects the first size estimate

- **WHEN** the provider reports a smaller context limit before emitting a response
- **THEN** a retry that fits retains both prompts
- **AND** the retry stays with the same authorized model and does not repeat completed tool work

#### Scenario: The protected messages cannot fit

- **WHEN** the protected prompts still exceed the available budget after permitted reductions
- **THEN** the gateway reports its request capacity error and does not send a request missing either prompt

#### Scenario: The eligible prior prompt is absent

- **WHEN** authorized replay has no prior source-backed prompt or the current turn relies on a provider-owned history path
- **THEN** the existing context behavior applies without recovering a prompt from outside the authorized replay
