## ADDED Requirements

### Requirement: Check the active chat owner when acting on queued messages

The Rust gateway SHALL require the current active session owner before reading or mutating queued work on behalf of a chat send, steering request, stop and send, background drain or restoration. It SHALL preserve the queue and consumed identities together on denial or failed commit.

#### Scenario: An earlier owner tries to promote an entry

- **WHEN** ownership changes or the session becomes inactive after admission but before a queued message is selected
- **THEN** the gateway rejects selection without revealing the queue, changing its order, withdrawing a pending steer or cancelling a turn

#### Scenario: A stale drain or restore reaches the database

- **WHEN** a background operation tries to drain, prune or restore work for a missing, inactive or differently owned chat
- **THEN** leave the current queue and consumed IDs unchanged
- **AND** send no queue update, start no provider and schedule no repeated drain for that owner

#### Scenario: A send loses access

- **WHEN** the owner is absent or loses the chat before a send joins, adds or claims an entry or checks a consumed ID
- **THEN** return the existing missing-session response without exposing message content or consumed status
- **AND** reject a changed busy-send project binding before saving the entry

#### Scenario: The owner stops and selects an attached message

- **WHEN** the active owner selects a held message with an attachment while a turn is active
- **THEN** run the selected message next with the original attachment and keep the remaining entries in their prior order and hold state
- **AND** preserve the consumed identity so replay cannot execute it twice

#### Scenario: A queue write fails

- **WHEN** the database cannot commit a promotion
- **THEN** preserve both pending guidance and the prior queue, and publish no successful update

#### Scenario: An ordinary queue remains eligible

- **WHEN** the owner and session are unchanged
- **THEN** keep existing duplicate detection, parked steering, malformed upload handling, capacity wakeups and retry after failed admission
