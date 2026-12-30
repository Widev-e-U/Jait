## ADDED Requirements

### Requirement: Long assistant replies

The gateway SHALL continue a provider attempt across arbitrary cumulative lengths of streamed thinking and reply text without imposing a combined response byte cutoff.

#### Scenario: An agent works through several tools

- **WHEN** a provider streams more than 128 KiB across thinking, replies and tool activity
- **THEN** individual and batched delivery both forward subsequent events in order and the full answer can complete

#### Scenario: The answer exceeds a journal record or request budget

- **WHEN** the serialized assistant response exceeds the journal record size or the working model history
- **THEN** complete text is stored in bounded records that commit together and rebuild one transcript
- **AND** model input stays bounded and tool calls remain paired with their results

#### Scenario: A provider fails or retries

- **WHEN** delivery fails, is cancelled or is rolled back after a long response
- **THEN** only acknowledged text from the retained attempt is eligible for recovery
- **AND** provisional tool deltas never authorize a tool execution
