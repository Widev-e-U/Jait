## ADDED Requirements
### Requirement: Collapsed tool icons
Chat SHALL display up to three original square row icons for completed groups and preserve the call count and result information.

#### Scenario: Finished group opens
- **WHEN** a reader opens a finished agent wrapper or regular tool group
- **THEN** the header SHALL keep the stationary icon stack and compact count with the full breakdown available on hover and to screen readers

#### Scenario: Group closes
- **WHEN** an expanded group of completed calls collapses
- **THEN** its icons enter from the right without vertical travel and expanding reveals the original rows

#### Scenario: History or reduced motion
- **WHEN** a collapsed group mounts from history or the reader prefers reduced motion
- **THEN** its icons appear without travel

#### Scenario: Agent is working
- **WHEN** an agent wrapper is streaming or has running or pending calls
- **THEN** its header shows a stationary stack of up to three top-level icons, a compact count, spinner and timer with the full breakdown available to assistive technology

### Requirement: Running code details
An expanded code call SHALL show its running status only in the header and keep the source visible.

#### Scenario: Waiting for output
- **WHEN** a running code call has no output yet
- **THEN** the header shows the running status once and the card ends after the source

#### Scenario: Output arrives
- **WHEN** the running code call streams output
- **THEN** the card shows that output below the source
