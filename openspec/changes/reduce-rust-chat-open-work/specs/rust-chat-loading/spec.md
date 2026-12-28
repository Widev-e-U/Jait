## ADDED Requirements

### Requirement: Terminal results keep chat history fast and correct
The gateway SHALL maintain accurate stream statistics when storing terminal results and recover stale statistics without weakening history validation.

#### Scenario: Command finishes outside an active turn
- **WHEN** a terminal result is recorded without an inline notice
- **THEN** the log position includes the result and the stream counts are unchanged

#### Scenario: Command finishes in an active turn
- **WHEN** a terminal result includes an inline notice
- **THEN** the notice is counted once and can be replayed in order

#### Scenario: Long existing chat has stale or absent statistics
- **WHEN** an authorized reader opens the chat repeatedly
- **THEN** the gateway recovers valid statistics without repeatedly parsing the full stream and returns the same visible messages

### Requirement: Registered profile briefings replay once
The gateway SHALL load model history when the briefing table exists, without accepting foreign messages or replaying an imported briefing twice.

#### Scenario: An imported and a new briefing share a log position
- **WHEN** a chat hands off with a registered briefing and receives another before the next turn
- **THEN** the gateway replays both once in order and continues to reject unregistered messages

### Requirement: Compatible sessions share bounded filesystem work
The gateway SHALL share project watches only within equivalent access scopes and preserve per-session notification and cleanup.

#### Scenario: Two compatible sessions watch one project
- **WHEN** the project changes
- **THEN** one watcher serves both sessions with their own surface identifiers

#### Scenario: A session closes or loses access
- **WHEN** one recipient is no longer authorized
- **THEN** it receives no more changes and remaining authorized recipients continue to receive changes

#### Scenario: Native watches are idle or lose events
- **WHEN** a Linux watch receives no changes
- **THEN** it performs periodic full scans less often than every two seconds and still reconciles promptly on structural changes or event loss
