## ADDED Requirements

### Requirement: Refresh device choices after node changes

The web client SHALL refresh provider device choices from the authenticated provider listing after node lifecycle notifications, including when a previous listing is still pending. Node announcements alone SHALL NOT confer eligibility for account creation.

#### Scenario: Two nodes register during a provider check

- **WHEN** Settings requests a fresh provider check and two nodes finish registration before the original gateway-only response arrives
- **THEN** the client makes one subsequent live provider read shared across subscribers and reflects both returned devices and their advertised provider types without a manual refresh or another forced CLI probe

#### Scenario: A selection survives an outdated response

- **WHEN** a provider request sampled a device as absent before it re-registered and the next listing confirms the same device still supports the chosen provider
- **THEN** the outdated response never clears the selection or switches the account target to Gateway

#### Scenario: A device leaves or the connection resumes

- **WHEN** a node disconnects or the gateway sends a registry snapshot while the provider cache is warm
- **THEN** the device picker uses the updated scoped listing even when a general registry message names additional devices

#### Scenario: A change overlaps a failed read

- **WHEN** a node notification arrives during a provider read that fails
- **THEN** active subscribers receive a follow-up read without waiting for the normal retry delay

#### Scenario: No subscribers remain

- **WHEN** the last provider subscriber leaves while a node refresh is pending
- **THEN** the client stops listening and does not start a follow-up request for that notification
