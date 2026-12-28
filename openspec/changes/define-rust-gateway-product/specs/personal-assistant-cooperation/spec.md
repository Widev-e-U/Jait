## ADDED Requirements

### Requirement: Give each user independent control over sharing

Jait SHALL maintain each user's personal preferences, memories and authority separately. Users SHALL be able to configure relationships and grant, change or revoke access by resource and permitted action. Access SHALL NOT become reciprocal automatically.

#### Scenario: Partners share a shopping list

- **WHEN** one partner permits the other to add items to a shared list
- **THEN** the other partner can add milk through their own assistant and both can see the change
- **AND** neither assistant gains access to the other person's private lists or payment methods

#### Scenario: A colleague can read but cannot edit

- **WHEN** a user shares a project summary with a colleague for reading and the colleague requests an edit
- **THEN** allow reading the summary, withhold the edit and keep unrelated project material private

### Requirement: Delegate bounded responsibilities

Jait SHALL allow a user to delegate a responsibility within their own authority and identify who granted it, who may act, the permitted actions and resources, and any time limits. It SHALL check current authority before executing delegated work and prevent unapproved onward delegation.

#### Scenario: A colleague covers a weekly update

- **WHEN** a colleague accepts responsibility for preparing a weekly draft from authorized project notes
- **THEN** their assistant can prepare the draft within the grant and identify the colleague as acting for the requester
- **AND** withhold publication or further delegation unless separately authorized

#### Scenario: Permission expires while work is queued

- **WHEN** the grant expires or is revoked before a queued update runs
- **THEN** block the update under that grant and tell the affected user what remains unfinished

### Requirement: Coordinate without disclosing private context

Each assistant SHALL verify the intended counterpart, enforce its own user's sharing and approval rules and exchange only authorized information needed for the joint task. An incoming proposal SHALL NOT substitute for user authorization.

#### Scenario: Two assistants find a meeting time

- **WHEN** both users authorize exchanging candidate times and their assistants identify a compatible slot
- **THEN** return the proposed time without exposing calendar entries, attendees or reasons for unavailability
- **AND** obtain any required confirmations before booking or sending invitations

#### Scenario: One party cannot commit

- **WHEN** one assistant accepts a proposed slot but the other user's authorization covers only checking availability
- **THEN** keep the meeting unconfirmed and request the outstanding decision from the appropriate user
