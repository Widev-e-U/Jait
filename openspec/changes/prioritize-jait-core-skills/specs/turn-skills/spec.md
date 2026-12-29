## ADDED Requirements
### Requirement: Native workflow selection
The gateways SHALL prefer relevant bundled email, calendar, browser, agents, memory, messenger, threads, meetings, tasks, jobs, history, homeassistant and settings workflows to automatic selection of competing external skills.

#### Scenario: Ordinary request
- **WHEN** a user asks to read their inbox and both Jait email and Himalaya are installed
- **THEN** the native workflow is preferred and Himalaya is excluded from automatic selection

#### Scenario: Explicit choice
- **WHEN** a user invokes /himalaya to read mail
- **THEN** Himalaya is retained and the native mail workflow is not automatically added

#### Scenario: Unavailable access
- **WHEN** a native workflow is disabled or its tools are unavailable
- **THEN** routing does not silently substitute a competing integration and the native instructions direct the assistant to explain missing access

#### Scenario: Independent work
- **WHEN** a separate workflow is relevant or explicitly requested
- **THEN** unrelated workflows remain eligible under the existing limits and permission filters

#### Scenario: Mere mention
- **WHEN** a user discusses Himalaya without asking to use it
- **THEN** its CLI instructions are not loaded automatically

#### Scenario: Email search terms
- **WHEN** a user searches for mail with an integration name in the subject or message body
- **THEN** the email workflow treats that name as search text and leaves the integration inactive unless explicitly invoked

#### Scenario: Discovery and ownership
- **WHEN** a query describes a supported task and an alternative matches more keywords
- **THEN** the relevant native skill is offered first, exact lookups still work, and later skill directories cannot replace a bundled core ID

#### Scenario: Short skill names
- **WHEN** a user invokes a bundled workflow by its slash command
- **THEN** the matching bundled skill uses the same unprefixed name and ID, and an exact search returns it ahead of a plugin with that display name

#### Scenario: Short command with arguments
- **WHEN** a user invokes a short command such as `/email check my email inbox` and the arguments also match a plugin named Email
- **THEN** automatic matching skips that plugin while still honoring an explicit request for its own ID

#### Scenario: Distinct tasks
- **WHEN** a user asks for a Messenger inbox, Outlook drafts, an email thread, saved meeting notes or a worker resume in English or German
- **THEN** the matching workflow is eligible and unrelated inbox, calendar, agent or worker guidance is excluded

#### Scenario: Ambiguous command arguments
- **WHEN** a user says `/messenger check my inbox` or `/meetings show my meetings`
- **THEN** the command resolves the ambiguous term, and an independent request for email or a calendar still selects that additional workflow

#### Scenario: Time and persistence
- **WHEN** the user requests a saved task, a scheduled action, a durable preference or a prior conversation
- **THEN** Jait distinguishes tasks, jobs, memory and history and never claims scheduling from saving a note

#### Scenario: Device and configuration requests
- **WHEN** the user asks for Home Assistant devices or Jait provider settings
- **THEN** Jait offers the dedicated workflow with scope, authorization and verification instructions and avoids activation for unrelated coding requests

#### Scenario: Worker delivery
- **WHEN** an enabled bundled core workflow is selected for a worker
- **THEN** its selected instructions are provided within the allowed scope and unrelated plugins remain available on demand

#### Scenario: Settings and router setup
- **WHEN** a user asks to open Jait settings or check the selected model with OmniRoute Setup installed
- **THEN** the general settings workflow takes priority and OmniRoute setup stays out of automatic selection
- **AND** an intentional request to set up OmniRoute still reaches the setup skill
