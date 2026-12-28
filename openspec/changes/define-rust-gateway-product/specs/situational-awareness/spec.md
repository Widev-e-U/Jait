## ADDED Requirements

### Requirement: Respect the scope of each observation

Jait SHALL support situational assistance using explicitly authorized sensors, cameras, audio, screens, location and connected devices. It SHALL check each source against the approved purpose, device, duration and scope before collection or use. It SHALL show the user which sources are active and why, and allow revocation. Observation alone SHALL NOT authorize retention, external disclosure or control of a device.

#### Scenario: An authorized window contains a presentation

- **WHEN** the user shares a presentation window for meeting assistance and switches to a private application
- **THEN** keep capture within the approved window or suspend it if that boundary cannot be maintained
- **AND** leave the microphone and camera off unless separately authorized

#### Scenario: A source is revoked during an activity

- **WHEN** the user revokes kitchen camera access while an authorized appliance timer remains available
- **THEN** stop camera capture and use immediately, update the active source display and continue only with permitted signals
- **AND** do not substitute another camera without authorization

#### Scenario: Two permissions have different purposes

- **WHEN** location is enabled for travel reminders and audio is enabled only for timer detection
- **THEN** exclude audio from travel inferences even while both sources are active

### Requirement: Offer useful help while accounting for uncertainty

Jait SHALL combine relevant permitted signals to infer activities and proactively assist the user. It SHALL distinguish direct observations from inferences, account for stale or conflicting evidence and accept corrections. It SHALL apply existing communication and action permissions to any response.

#### Scenario: A presentation is underway

- **WHEN** a shared presentation window and an authorized meeting signal indicate that the user is presenting
- **THEN** defer nonurgent questions within the user's preferences and reassess them when the presentation ends

#### Scenario: A kitchen task may need attention

- **WHEN** an authorized appliance timer expires and a permitted sensor suggests the user has left the kitchen
- **THEN** proactively report the timer through an appropriate authorized channel
- **AND** avoid claiming the kitchen is empty or changing appliance settings without authority

#### Scenario: A user corrects a mistaken inference

- **WHEN** Jait infers the user is commuting from stale location data and the user says they are home
- **THEN** apply the correction immediately and reassess any pending travel prompts without requiring persistent memory

### Requirement: Learn transparently within each source's retention settings

Jait SHALL automatically learn useful patterns, habits and circumstances from authorized observations where learning is permitted. Users SHALL be able to configure retention per source, disable learning, inspect the basis and expiry of inferred memories, correct them and delete them. Jait SHALL respect each contributing source's limits and the current conversation's memory rules.

#### Scenario: An inferred preference can be corrected

- **WHEN** repeated permitted observations suggest the user prefers quiet mornings
- **THEN** show the inference, its source, rationale and retention period without requiring retained recordings
- **AND** if the user corrects it to weekday mornings, apply that correction to subsequent recommendations

#### Scenario: Two sources allow different uses

- **WHEN** calendar patterns may be remembered for thirty days but screen activity is limited to live assistance
- **THEN** save only conclusions supported independently by the calendar and expire them under its retention rule
- **AND** exclude the screen activity from persistent learning

#### Scenario: Learning is normally enabled but this conversation is temporary

- **WHEN** the user shares a screen in a temporary or read-only conversation
- **THEN** create no persistent memory from that interaction even if the source normally permits learning

#### Scenario: The user deletes a learned habit

- **WHEN** the user confirms the [reviewed deletion](../permanent-deletion/spec.md) of an inferred habit
- **THEN** remove it from Jait-managed memories, indexes and caches without deleting unrelated preferences
- **AND** disclose any remaining copies that cannot be removed or verified

### Requirement: Require separate permission to retain raw recordings

Jait SHALL discard raw observations after processing by default. It SHALL retain recordings only with explicit authorization covering the source, purpose and retention period. It SHALL enforce recording expiry independently of any permission to retain learned patterns.

#### Scenario: Learning is permitted without recording retention

- **WHEN** microphone input supports an authorized inference but the user has not authorized recording retention
- **THEN** discard the audio after processing and keep no replayable copy in logs, caches or tool evidence

#### Scenario: Recording permission is limited to one source

- **WHEN** the user authorizes keeping meeting audio for one day and permits live screen assistance
- **THEN** retain only the authorized audio for that purpose and do not save screen recordings
- **AND** remove the audio at expiry even if related preferences have a longer permitted lifetime

### Requirement: Recognize consenting people and keep personal contexts separate

Jait SHALL use authorized relationship information to interpret requests and adapt interactions to identity, permissions and circumstances. It SHALL obtain each individual's consent before recognizing them and stop recognition when that consent is withdrawn. It SHALL isolate personal context across users and check authorization independently of recognition or relationship.

#### Scenario: A relationship helps interpret a request

- **WHEN** a user asks for a gift idea for their partner and has shared the partner's interest in gardening
- **THEN** use that permitted detail to suggest a gift without retrieving the partner's private conversations

#### Scenario: Two people use one device

- **WHEN** a second consenting person takes over a shared device and signs in
- **THEN** use their own preferences and permitted shared information, hide the previous user's private context and keep new memories in the correct account

#### Scenario: A recognized person asks for private information

- **WHEN** a recognized partner asks to hear the user's private messages without permission
- **THEN** withhold the messages and their contents regardless of the relationship

#### Scenario: A private response has an audience

- **WHEN** an authenticated user requests a sensitive update while other people can hear the speaker
- **THEN** offer a private delivery option without announcing sensitive details or requiring identification of bystanders

#### Scenario: The speaker is uncertain

- **WHEN** Jait cannot reliably tell who is speaking
- **THEN** offer general help without guessing a personal context
- **AND** require appropriate verification before accessing private information or acting under a person's authority

#### Scenario: A person declines or withdraws recognition

- **WHEN** a person declines or revokes recognition even though the device owner permits it
- **THEN** keep recognition disabled for that person and allow ordinary interaction without automatic identification
