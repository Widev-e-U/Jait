## ADDED Requirements

### Requirement: Independent searches in one tool call
The Rust gateway SHALL support a batch of tool queries under the existing `tools.search` name while retaining single-query behavior.

#### Scenario: An agent needs several capabilities
- **WHEN** an agent supplies `queries` and an optional `limitPerQuery`
- **THEN** each query receives the same ranking as an independent search over the same visible tools and the same limit
- **AND** ordered `results` entries preserve the query and its ranked tool names, including repeated queries and empty lists
- **AND** the search handler returns one full definition per tool in `matches`, in first occurrence order

#### Scenario: Existing agent sends one query
- **WHEN** a caller supplies `query` and optional `limit`
- **THEN** the existing defaults, clamping, ranking, response shape and empty result behavior remain available

#### Scenario: A valid batch exceeds the native chat result budget
- **WHEN** full definitions would exceed the native chat byte limit
- **THEN** the turn may omit duplicate parameter schemas from its response while preserving query groups and names for authorized activation
- **AND** if the smaller result still exceeds the limit, the turn returns a bounded error suggesting a smaller batch
- **AND** direct and MCP search responses retain their full definitions

#### Scenario: An ambiguous or oversized batch arrives
- **WHEN** input mixes modes, omits both, contains an invalid entry, exceeds eight queries or requests over forty result slots
- **THEN** the gateway rejects the input before ranking and explains how to correct it

#### Scenario: Restricted tools appear relevant
- **WHEN** a search matches a disabled tool or a tool outside the session or owner scope
- **THEN** neither the query groups nor the shared definitions expose that tool
- **AND** the existing turn only activates authorized definitions

### Requirement: Discovery guidance and presentation
Jait SHALL explain how to batch searches when available and show how the separate queries fared in one chat card.

#### Scenario: Several searches are known
- **WHEN** the agent has access to tool search
- **THEN** the instructions favor reusing available tools and one call with independent queries for the missing capabilities

#### Scenario: The user inspects the search
- **WHEN** a completed batch is visible in chat
- **THEN** the row identifies the number of searches and distinct tools
- **AND** the expanded card relates queries to results and shows a shared tool description once
