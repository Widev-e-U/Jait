## ADDED Requirements

### Requirement: Recheck Outlook draft send authority after comparison

The gateway SHALL require both an unchanged reviewed Outlook draft and current permission in the same personal chat and mailbox after the final provider read. It SHALL withhold the send request if it cannot establish either condition.

#### Scenario: Authority changes during attachment lookup

- **WHEN** an approved draft remains unchanged but the user disables the send tool, the original chat loses its project binding or the approved mailbox changes during the final attachment lookup
- **THEN** return a generic review-required failure and send no message
- **AND** reveal no credentials, provider diagnostics or attachment contents

#### Scenario: The review is missing or stale

- **WHEN** an Outlook draft lacks individual approval or its reviewed version, recipients or attachments have changed
- **THEN** withhold the send request and preserve the existing review requirement
- **AND** do not treat later restoration of access as approval to retry

#### Scenario: Current approval and permission

- **WHEN** the current draft matches a fresh individual approval and the original chat, tool and mailbox remain authorized after comparison
- **THEN** submit the selected draft once and preserve the existing success response
- **AND** do not repeat the request if the provider outcome is uncertain
