## ADDED Requirements

### Requirement: Choose when and where to communicate

Jait SHALL preserve system notifications for chat results, replies, agent decisions and interactive questions according to user settings. It SHALL use available, authorized context about availability, focus, habits, urgency and preferred channels to choose content, timing, device and interruption level. Explicit controls SHALL take precedence over inferred habits.

#### Scenario: Focused work on a Windows PC

- **WHEN** a routine chat result arrives during focused work and the user allows silent notifications
- **THEN** keep the result available as a system notification with a way to open the result without demanding immediate attention

#### Scenario: A decision cannot wait until the user returns

- **WHEN** a commitment is at risk before the user returns to the PC and the preferred available channel is the phone
- **THEN** send an actionable alert there within the user's settings and explain the deadline and consequence of waiting

#### Scenario: The user's availability is unknown

- **WHEN** focus or presence information is unavailable
- **THEN** follow configured notification preferences without assuming availability or acquiring new access

### Requirement: Let the user resolve a question from the notification

Jait and its agents SHALL be able to initiate relevant questions beyond approval requests. They SHALL explain what is needed and why in plain language, provide useful options or a direct reply whenever safe and supported, and otherwise open the exact pending interaction. They SHALL preserve privacy and confirmation requirements on every surface.

#### Scenario: A quick choice on a watch

- **WHEN** the user needs to select a meeting time and the watch supports safe inline choices
- **THEN** show the meeting context and available times with a way to select one or suggest another
- **AND** keep any separate permission needed to send invitations intact

#### Scenario: The agent needs a free-form answer

- **WHEN** an agent needs to know which audience a report should address and the phone supports direct reply
- **THEN** ask in the notification, explain how the answer affects the report and accept a reply there
- **AND** return the answer to the requesting agent and resume authorized work

#### Scenario: A notification cannot safely contain the decision

- **WHEN** a locked device could expose sensitive details or the device lacks the controls needed for informed confirmation
- **THEN** show only permitted information and offer a direct route to the specific question after authentication
- **AND** preserve the context and required safeguards without making the user find the original chat

### Requirement: Resolve each question once across devices

The gateway SHALL associate responses with the intended user and pending question, accept at most one resolution, and propagate the outcome to linked devices as they reconnect. Delivery, dismissal and silence SHALL NOT count as answers or approval.

#### Scenario: A second device replies late

- **WHEN** the user answers on the phone and an offline watch submits a different answer after reconnecting
- **THEN** preserve the accepted answer, show the question as resolved and avoid repeating the resulting action

#### Scenario: A user dismisses an approval alert

- **WHEN** the user dismisses an alert without making a decision
- **THEN** leave the approval pending and continue independent authorized work

### Requirement: Escalate unanswered questions proportionately

Jait SHALL reassess urgency, consequences of delay, availability and user preferences before each contact attempt. It SHALL choose the least disruptive authorized channel likely to reach the user in time, including a voice call when permitted and justified. It SHALL respect pauses, quiet hours and explicit exceptions, and SHALL NOT infer consent from silence.

#### Scenario: An unattended PC and a reachable watch

- **WHEN** a decision is due soon, the PC is unattended and the user's authorized watch supports a timely response
- **THEN** offer the same pending decision on the watch without requiring an intermediate phone alert

#### Scenario: A voice call is warranted

- **WHEN** waiting risks substantial preventable loss, silent notifications are unlikely to reach the user in time and the user permits calls in these circumstances
- **THEN** call the user, explain the urgency within privacy limits and offer a way to resolve the pending question
- **AND** keep any required authentication and approval in force

#### Scenario: Quiet hours exclude calls

- **WHEN** an urgent question remains unanswered during quiet hours and the user's rules permit only silent alerts
- **THEN** restrict contact to permitted silent alerts even if calls are normally allowed
- **AND** leave any action requiring approval pending

#### Scenario: A routine request gets no response

- **WHEN** a routine question can wait and the only change is elapsed time
- **THEN** avoid escalating to a more disruptive channel

#### Scenario: An answer arrives before a queued call

- **WHEN** the user answers on another device before the call starts
- **THEN** suppress the queued call and further reminders for that question

### Requirement: Continue conversations across modes, devices and agents

Jait SHALL support the same conversational goals and authorized tool use in voice and text. It SHALL preserve relevant permitted context, corrections, pending decisions and task progress across device, interface and agent changes. It SHALL adapt the interaction to the available controls while enforcing authentication, permissions and retention rules throughout.

#### Scenario: An outbound call changes direction

- **WHEN** the user pauses the original scheduling question, reprioritizes a project and requests a new task by voice
- **THEN** apply the priority change, start the authorized work and keep the scheduling decision pending
- **AND** allow the user to return to the original question without restating it

#### Scenario: A spoken request continues on a screen

- **WHEN** the user starts comparing options on a watch, corrects the budget by voice on the phone and asks to see the comparison on an authorized PC
- **THEN** present the comparison using the corrected budget and retain the current selection if still valid
- **AND** reflect a choice made on screen in the conversation without requesting it again

#### Scenario: A specialist takes over

- **WHEN** a user hands a task to a specialist after an authorized tool has already completed a step
- **THEN** provide the permitted goal, constraints, verified results and pending steps so the specialist can continue without repeating the action
- **AND** withhold restricted context and explain any resulting blocker without disclosing protected details

#### Scenario: Voice cannot complete a protected step

- **WHEN** a spoken request reaches a step requiring authenticated visual review
- **THEN** open the pending review on the user's chosen authorized device and resume from its confirmed outcome
- **AND** do not treat a device switch or spoken acknowledgment as the required authentication

#### Scenario: A temporary conversation moves to another device

- **WHEN** the user continues a temporary voice conversation in text on another authorized device
- **THEN** retain the working context for the active conversation without creating persistent history or new memories

### Requirement: Control voice activation across devices

Jait SHALL support manual activation, configurable wake words and continuous conversation on capable devices. It SHALL respect device-specific listening settings, indicate the active mode and provide a way to stop. It SHALL coordinate devices to avoid duplicate responses and actions.

#### Scenario: Manual activation with wake words disabled

- **WHEN** a user disables wake words on a PC and manually starts a voice conversation there
- **THEN** accept speech and follow-up questions without requiring a wake word
- **AND** end conversational listening when the user stops and leave wake words disabled

#### Scenario: Nearby devices hear the same wake word

- **WHEN** a phone and PC both detect the configured wake word for one request
- **THEN** select one eligible device according to user preferences and current activity
- **AND** respond and execute the request only once

#### Scenario: A conversation moves to a device with its microphone disabled

- **WHEN** a user continues a phone conversation on a PC with microphone access disabled
- **THEN** offer the existing context in text without enabling the PC microphone

### Requirement: Authorize ambient assistance separately

Jait SHALL require explicit authorization before interpreting surrounding activity outside an active conversation. It SHALL limit ambient processing to the authorized purpose, devices and duration, indicate when it is active and stop on revocation or expiry. Listening permission alone SHALL NOT authorize retaining recordings, sharing audio or executing instructions overheard in the environment.

#### Scenario: Wake-word detection alone is enabled

- **WHEN** nearby people speak while only wake-word detection is enabled
- **THEN** restrict processing to activation detection and do not turn background speech into tasks or memories

#### Scenario: A user authorizes one ambient task

- **WHEN** the user asks the kitchen device to listen for the oven timer for the next twenty minutes
- **THEN** limit detection to that sound on that device and notify the user if detected
- **AND** stop monitoring when the task completes, permission expires or the user revokes it, whichever happens first

#### Scenario: A user revokes ambient access during a conversation

- **WHEN** the user disables ambient assistance while keeping a voice conversation active
- **THEN** stop ambient processing immediately and keep only the authorized conversation active
