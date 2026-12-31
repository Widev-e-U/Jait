## ADDED Requirements

### Requirement: Keep coding useful and routine requests small
The gateway SHALL retain coding guidance, active authority, recovery, project instructions, verification and limits when reducing the instructions sent on ordinary project turns. It SHALL keep display procedures proportional to the request.

#### Scenario: An ordinary programming task
- **WHEN** a developer asks for a bug fix with the usual project grants
- **THEN** the provider receives coding, testing, terminal and recovery guidance without full browser, download and interactive display tutorials
- **AND** consent, external request review, evidence boundaries and project output locations remain in effect

#### Scenario: A local model without a browser
- **WHEN** a local model handles a programming request with file and terminal access but no browser tools
- **THEN** the gateway retains coding, consent, recovery, history, file placement and download rules
- **AND** no browser procedure or interactive display example is included in the routine request

#### Scenario: A version-specific model
- **WHEN** live chat uses GPT-5.1 or GPT-5.2
- **THEN** the gateway uses that version's coding instructions and reminder
- **AND** standalone callers retain their registration order and configured local backends take precedence

#### Scenario: File formats in a repair request
- **WHEN** a developer asks to fix a PDF parser or debug a GIF decoder
- **THEN** the gateway omits optional delivery and display examples
- **AND** a separate request in the same message to show a chart still selects the chart guidance

#### Scenario: A visual follow-up
- **WHEN** the developer asks to show a browser interaction or deliver an artifact
- **THEN** the relevant instructions are available on native and external turns including reused sessions
- **AND** the additional guidance grants no tools and requires no replay of prior messages

#### Scenario: A request combines several outputs
- **WHEN** a user asks for a chart, a GIF and a downloadable report in a session with the required tools
- **THEN** the gateway adds the relevant examples and delivers the core file placement, inline image, privacy and download rules once

#### Scenario: A notification quotes a request for a chart
- **WHEN** an internal notification or the contents of an attachment mention a chart without a user request for one
- **THEN** neither native nor external providers receive the optional chart instructions

#### Scenario: A coding session approaches the provider's limit
- **WHEN** optional presentation details would make a native request exceed its input budget
- **THEN** omit those examples before shortening history or dropping tool definitions
- **AND** keep essential instructions and report the decision and estimated cost without recording the request text in the context diagnostic

#### Scenario: A restricted turn
- **WHEN** the user asks a question or restricts the available tools
- **THEN** the instructions respect the active mode, project, persona and grants and preserve the user's own text

### Requirement: Budget long turns and goal controls
The gateway SHALL send periodic reminders only after each four completed rounds of an eligible continuous turn. It SHALL defer unused goal management schemas in ordinary native chats without disabling authorized goal actions.

#### Scenario: A continuous turn runs for twenty requests
- **WHEN** a provider supplies a periodic reminder
- **THEN** it appears only on requests 5, 9, 13 and 17 and never in stored history

#### Scenario: A developer starts a goal
- **WHEN** no goal is running and a developer asks Jait to start one
- **THEN** the model can start the goal and access its permitted controls in the same turn
- **AND** existing goals keep their permitted controls and disabled tools stay disabled

### Requirement: Respect skill invocation preferences
The gateway SHALL exclude manual-only skills from automatic ranking and loading, including worker routing, and recheck restrictions when reading the selected file.

#### Scenario: A private turn
- **WHEN** a chat has an isolated context, is still starting with fresh context, or asks directly about personal history or memory
- **THEN** automatic skill selection uses local rules without sending the question to a separate ranking model
- **AND** a tool-free question, temporary request or automated continuation cannot trigger a manual workflow

#### Scenario: A side question uses an external provider
- **WHEN** the user names a manual skill in an external text-only side question
- **THEN** no skill is selected and no skill card appears
- **AND** an ordinary project session can still use the same explicit command when enabled

#### Scenario: A coding request includes a private question
- **WHEN** a cached programming skill matches a request that also mentions a private topic near the end
- **THEN** the gateway checks privacy before sending anything to the separate skill selection model
- **AND** the fast check avoids scanning unrelated domains while preserving the original shortlist and local selection

#### Scenario: An ordinary question matches a manual workflow
- **WHEN** a question shares words with a skill declaring disable-model-invocation as true
- **THEN** automatic matching and ranking cannot inject that skill
- **AND** an explicit command can select it only while enabled and in scope

### Requirement: Ground personal answers in permitted records
The gateway SHALL recognize direct personal reflection requests in English and German and guide the assistant to distinguish current user evidence from superseded decisions and inference. It SHALL retain the existing limits on sources.

#### Scenario: A change of mind
- **WHEN** the user asks what they have changed their mind about
- **THEN** the assistant can search for dated user statements and check later corrections through authorized tools without loading personal history into unrelated coding prompts

#### Scenario: A developer asks about themselves
- **WHEN** a user asks what kind of programmer they are or what they previously said about an editor in English or German
- **THEN** the gateway can select permitted history and memory skills without sending the question to the separate skill selection model
- **AND** the history search keeps the specific topic, even when unrelated messages repeat the question wording
- **AND** a test fixture quoting a question, a request to debug memory usage or an identity command stays on the programming path

#### Scenario: A general question about preferences
- **WHEN** an earlier message uses “I prefer” and a later one uses “I now” to correct it
- **THEN** a general profile search can return both messages with the correction first in the same project
- **AND** a specific question about an editor excludes unrelated matches on question words such as “tell”

#### Scenario: The decision is near the end of a long message
- **WHEN** an authorized personal search finds a matching statement far from the beginning of a message
- **THEN** return a bounded excerpt around the match, its date and source identifiers without a second copy of the message prefix
- **AND** keep the original message and ordinary code search results unchanged

#### Scenario: Memory in software
- **WHEN** the user asks to investigate memory usage, a memory module or an allocator in a program
- **THEN** this does not select personal reflection
- **AND** an independent request to check saved memory in the same message is still recognized and kept out of the separate ranking model

#### Scenario: Unavailable voice sources
- **WHEN** a live voice tool has no working lookup for a requested source
- **THEN** the session must not present that source as searched with zero results
