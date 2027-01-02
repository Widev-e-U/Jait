## ADDED Requirements

### Requirement: Keep installed plugin reads private

The gateway SHALL prevent storage of GET and HEAD responses from the plugin list, plugin detail and configuration routes, including denials.

#### Scenario: An authenticated user reads plugin configuration

- **WHEN** the user lists plugins or opens the record or configuration for a URL-encoded plugin ID
- **THEN** GET returns the stored data with a single private, no-store policy
- **AND** HEAD returns the same status and policy with an empty body

#### Scenario: A read is denied or does not find a plugin

- **WHEN** a signed-out user requests a plugin read or an authenticated user requests a missing plugin
- **THEN** the gateway preserves the authentication or missing-record status and prevents storage
- **AND** the error does not disclose plugin configuration

#### Scenario: The ID is scan

- **WHEN** the user sends GET or HEAD to the plugin named scan
- **THEN** the gateway looks up that ID without discovering or enabling plugins
- **AND** explicit lifecycle requests retain their original semantics
