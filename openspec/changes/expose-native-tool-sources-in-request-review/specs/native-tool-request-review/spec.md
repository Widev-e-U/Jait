## ADDED Requirements

### Requirement: Show retained native tool sources for a request attempt

The Rust gateway SHALL report projected tool results with trusted native source identity in bounded owner-scoped request diagnostics. Each reported result SHALL include its exact trace reference, an estimated token contribution and whether it is a complete paired tool result or a shortened result. Removal during request sizing SHALL remove the source from the diagnostics for that attempt.

#### Scenario: An earlier tool result is shortened for the provider

- **GIVEN** a native request with a retained result that is shortened by the coordinator or native provider
- **WHEN** the current chat owner reviews the request attempt
- **THEN** the gateway identifies the exact saved call and message, its paired-result role, the shortened form and its estimated token contribution
- **AND** the existing exact trace lookup returns the retained original when current authorization permits it

#### Scenario: Only the final projected results appear

- **GIVEN** a request with an eligible full result, a removed result and content that imitates a source reference
- **WHEN** the gateway creates the request diagnostics
- **THEN** the full result is recorded and the removed result and imitated reference do not create source entries
- **AND** if the number of known sources exceeds the diagnostic limit, the output indicates an incomplete list

#### Scenario: The caller lacks current review or trace authority

- **WHEN** a foreign account asks for the review or a shared participant receives conversation frames
- **THEN** they receive no tool source diagnostics
- **AND** an exact lookup still enforces the current owner, worker scope and retention checks
