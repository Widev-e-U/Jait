## ADDED Requirements
### Requirement: Side conversation tool history
The chat SHALL group inherited tool summaries into a collapsed read-only card.
#### Scenario: Opening a side question
- **WHEN** a saved assistant message contains the gateway tool snapshot
- **THEN** it shows a compact count and expands to separate tool names, statuses and plain summaries with an incomplete snapshot warning
#### Scenario: Regular reply
- **WHEN** ordinary prose mentions a snapshot
- **THEN** the reply retains normal formatting

### Requirement: Compatible question selection
Question sessions SHALL start with the parent selection and preserve gateway isolation.
#### Scenario: Parent uses an external model
- **WHEN** a regular side question opens from an external provider
- **THEN** the question keeps the provider, model, effort and style and uses supervised text-only execution
#### Scenario: Manual fork
- **WHEN** a manual fork opens
- **THEN** its provider selection remains independent of question handling
#### Scenario: Gateway refuses a provider
- **WHEN** chat admission reports an unsupported provider
- **THEN** explain the incompatible selection without rendering the raw response
