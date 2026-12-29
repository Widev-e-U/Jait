## ADDED Requirements

### Requirement: Meeting completion must discard filtered text

Native meeting questions and summaries SHALL discard text when the configured completion provider reports `content_filter`.

#### Scenario: Provider sends filtered text

- **WHEN** a completion has nonempty text and reports `content_filter`
- **THEN** the gateway uses its existing incomplete-response handling
- **AND** the filtered text is neither returned as an answer nor retained as summary text

#### Scenario: Provider omits the finish reason

- **WHEN** a completion contains nonempty text and omits the finish reason
- **THEN** the gateway continues to accept the text
