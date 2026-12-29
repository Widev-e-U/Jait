## ADDED Requirements

### Requirement: Session updates have unambiguous fields

The Rust gateway SHALL reject a PATCH /api/sessions/:id object that repeats any top-level name, fallbackName, nodeId, provider, model or reasoningEffort key after JSON decoding.

#### Scenario: An update includes conflicting choices

- **GIVEN** a signed-in owner with a personal session
- **WHEN** an update repeats a recognized field, including identical values, a null first value or escaped spelling
- **THEN** the gateway SHALL return HTTP 400 with FST_ERR_CTP_INVALID_JSON_BODY and leave the entire stored session unchanged

#### Scenario: Nested metadata uses a selection key

- **WHEN** the owner supplies one name and one model alongside nested model keys
- **THEN** the gateway SHALL return HTTP 200 and persist the top-level name and model

#### Scenario: A different account attempts to rename the chat

- **WHEN** another account supplies a single valid name
- **THEN** the gateway SHALL retain the existing HTTP 404 response
