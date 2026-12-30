## ADDED Requirements
### Requirement: Discover paired desktops
Interactive users SHALL see only their own connected, ready paired desktops via computer.targets, independent of worker sharing or file registration.

#### Scenario: Ordinary desktop
- **WHEN** an owner lists a desktop without resource sharing or terminal permission
- **THEN** the result includes its node ID and a false terminal grant without granting access

#### Scenario: Invalid ownership
- **WHEN** another user lists targets or the credential has been revoked
- **THEN** the desktop is absent

### Requirement: Review paired operations
The gateway SHALL require individual review for each remote file or terminal call and honor paired terminal resize events.

#### Scenario: Personal chat
- **WHEN** a personal chat targets a remote desktop for a file read
- **THEN** the owner must approve that specific read before dispatch

#### Scenario: Terminal resize
- **WHEN** the owner resizes the paired terminal
- **THEN** the shell reports the new dimensions
