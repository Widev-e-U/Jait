## ADDED Requirements

### Requirement: Label native model input estimates and unavailable cost

The Rust gateway SHALL label native context size and its input category contributions as estimates and preserve separately reported provider input and output totals. A native stored usage summary with token totals alone SHALL identify unavailable monetary cost as unknown.

#### Scenario: A native provider reports aggregate usage only

- **GIVEN** a native request with estimated input contributions from instructions, history, tool results or schemas
- **WHEN** the provider supplies aggregate input and output totals without billing information
- **THEN** the gateway labels the context usage figures as estimated and preserves the exact reported totals independently
- **AND** an authorized context trace exposes the reported totals and unknown monetary cost

#### Scenario: No provider usage was reported

- **WHEN** a provider finishes a request without reporting token usage
- **THEN** the available context estimates remain estimates
- **AND** the gateway does not store measured token totals for that request

#### Scenario: A foreign owner requests context usage details

- **WHEN** an account without current chat ownership asks for its context trace
- **THEN** the gateway discloses no stored usage summary
