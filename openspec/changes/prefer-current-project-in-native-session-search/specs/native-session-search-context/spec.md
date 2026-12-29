## ADDED Requirements

### Requirement: Prefer the active project during an unscoped native conversation search

The Rust gateway SHALL prefer authorized matches from the active chat's accessible project when the native agent searches prior conversations without an explicit chat or thread target. It SHALL preserve text relevance and recency within each group, the result limit and the existing source identifiers. It SHALL use only the authenticated execution context to establish the project preference.

#### Scenario: An older matching project decision survives newer results elsewhere

- **GIVEN** a native conversation is attached to an accessible project
- **AND** an older message and linked thread from that project match the topic alongside newer matches from another project
- **WHEN** the agent runs an unscoped `session.search`
- **THEN** the current project matches take priority within the result limit
- **AND** any remaining space can hold other matches returned by the existing authorized search

#### Scenario: The caller narrows the search or has no verified project

- **WHEN** the caller specifies a chat or thread, has a same-chat tool restriction or has no verified current project
- **THEN** the gateway uses the existing filtered search and ranking

#### Scenario: A match belongs to another account

- **WHEN** another account owns a matching message or thread activity, including activity linked to the active project
- **THEN** the caller's search omits that content and its source identifiers
