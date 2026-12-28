## ADDED Requirements

### Requirement: Preserve source history during structured compaction

Jait SHALL maintain a structured working summary of goals, decisions, corrections, constraints, verified results and unfinished work with references to permitted source material. Compaction SHALL preserve original messages and tool evidence within applicable retention rules. Access, suppression, deletion and conversation mode restrictions SHALL apply to every representation.

#### Scenario: An exact instruction matters after compaction

- **WHEN** a summary omits a detail needed to implement a previous decision
- **THEN** retrieve the relevant original passage within current permissions and verify the detail before proceeding
- **AND** keep the original conversation available for authorized inspection

#### Scenario: Access changes after summarization

- **WHEN** a user suppresses information that appears in an older summary
- **THEN** exclude it from subsequent model input, including cached excerpts and summaries

### Requirement: Select relevant evidence dynamically

Jait SHALL retrieve permitted context as the task changes and rank candidates by relevance, reliability and recency. It SHALL distinguish current instructions from superseded decisions and avoid redundant copies.

#### Scenario: An old architectural constraint remains in force

- **WHEN** the user returns to a component after months of unrelated messages
- **THEN** rank its still-applicable design decision above newer unrelated discussions and retrieve only the relevant evidence

#### Scenario: A correction changes one part of a decision

- **WHEN** a user revises a storage location but leaves the earlier retention period unchanged
- **THEN** use the new location and preserve the original retention period even if the old location appears more often

### Requirement: Budget context for the active model and task

Jait SHALL allocate tokens per request within the selected model's capacity and applicable cost limits. It SHALL protect active instructions, relevant constraints and pending work, reserve room for output and tool use, and reduce lower-value material first.

#### Scenario: A large tool result competes with the current task

- **WHEN** a build log would crowd out the user's latest correction or leave insufficient room for a reply
- **THEN** include the relevant failure excerpt and a reference to the permitted original log while retaining the correction

#### Scenario: An approved model switch reduces capacity

- **WHEN** the newly selected model cannot fit the previous input
- **THEN** rebuild the working context for its capacity without repeating verified work
- **AND** if essential constraints still cannot fit, narrow the task into safe steps or report the specific limitation without silently dropping constraints

### Requirement: Explain request context and its cost

Jait SHALL let users inspect the authorized sources included in each request, their selection reasons and whether they were summarized or included directly. It SHALL show request token usage and monetary cost, with source contributions where available. It SHALL distinguish provider-reported figures, estimates and unavailable data while enforcing access and retention limits.

#### Scenario: An answer draws on a compacted chat and a tool result

- **WHEN** the user asks what context was sent for that answer
- **THEN** identify the summary and tool excerpt, explain their selection and link to permitted originals
- **AND** distinguish included sources from search candidates that were never sent

#### Scenario: Only aggregate usage is reported

- **WHEN** the provider reports total input and output tokens without source-level billing or a known price
- **THEN** show reported totals, label any estimated source contributions and mark unavailable cost as unknown

### Requirement: Apply user controls when assembling context

Jait SHALL support pinning, unpinning, exclusion and correction through direct controls and natural language. It SHALL show the effective scope and apply rules consistently across retrieval, compaction, agent handoffs and context reconstruction. Pins SHALL respect authorization, suppression and capacity limits.

#### Scenario: A project exclusion survives reconstruction

- **WHEN** the user says “Stop considering the old database architecture for this project”
- **THEN** show the project scope and exclude the obsolete design from future project context, including summaries and delegated work
- **AND** preserve original history and leave unrelated projects unaffected

#### Scenario: A pinned constraint survives compaction

- **WHEN** a user pins a requirement in chat and the conversation is summarized
- **THEN** retain the authorized requirement in subsequent requests within scope and show that it was pinned
- **AND** unpinning restores normal relevance ranking without deleting the source

#### Scenario: A pinned source becomes restricted

- **WHEN** access to a pinned source is revoked
- **THEN** exclude its protected contents and explain that the pin cannot be honored without revealing restricted details

#### Scenario: A correction supersedes a summary

- **WHEN** the user corrects a deployment target in the context controls
- **THEN** use the corrected target on the next request and after rebuilding context from older evidence
- **AND** let the user inspect and revise the correction without rewriting the original transcript

### Requirement: Reconcile evidence with the user's intent

Jait SHALL investigate contradictory information autonomously within existing permissions and budgets. It SHALL weigh direct evidence, authority for the claim, freshness, scope and user intent. It SHALL distinguish actual state, earlier decisions and intended outcomes. It SHALL ask when ambiguity materially affects the result or falls under the rules below for decisions requiring user input. Required approvals remain in force.

#### Scenario: History, documentation and deployed state differ

- **WHEN** an old chat mentions SQLite, a design document proposes PostgreSQL and an authorized check confirms that production currently uses MySQL
- **THEN** answer a question about the current production database with MySQL and identify the supporting observation
- **AND** distinguish the proposal and historical reference without requesting a choice or initiating a migration

#### Scenario: A newer source describes a different environment

- **WHEN** a recent development configuration names SQLite and the user asks about production
- **THEN** check permitted production evidence before answering and disclose uncertainty if the production state cannot be verified

#### Scenario: The user has already specified the target

- **WHEN** the user explicitly requests a PostgreSQL migration plan and the current deployment uses MySQL
- **THEN** prepare the plan using MySQL as the starting point and PostgreSQL as the target without asking the user to repeat the choice
- **AND** keep execution outside the planning request

#### Scenario: Two plausible targets remain

- **WHEN** the user asks to prepare a migration and authorized investigation finds two conflicting approved targets with no evidence that either supersedes the other
- **THEN** complete target-independent checks, explain the consequence of each choice and ask which target to use before preparing target-specific steps

### Requirement: Maintain accurate knowledge over time

Jait SHALL detect potentially stale knowledge during relevant work and proportionate reviews, verify changes against authorized evidence, reconcile duplicates and proactively update documentation within its editing authority. It SHALL preserve historical decisions and their rationale subject to retention, suppression and deletion rules.

#### Scenario: An old instruction is still valid

- **WHEN** a review flags an old build command and current project evidence confirms it still works
- **THEN** keep the instruction current without replacing it solely because of its age

#### Scenario: A decision is superseded

- **WHEN** an approved decision replaces an earlier storage policy
- **THEN** use the replacement for current work and link the earlier decision to its successor
- **AND** retain the earlier rationale for permitted historical questions without presenting it as current guidance

#### Scenario: Duplicate entries have compatible permissions

- **WHEN** two memories record the same preference for the same person, scope and retention period
- **THEN** present one effective preference, preserve both source references and avoid counting repetition as independent evidence

#### Scenario: Similar records have different audiences

- **WHEN** a private memory contains additional details about a shared project decision
- **THEN** keep private details and source references out of shared knowledge even when the shared conclusion matches

#### Scenario: A verified change makes a guide inaccurate

- **WHEN** a completed migration changes the supported setup procedure and Jait has authority to maintain the guide
- **THEN** update the affected instructions proactively and verify them against the current procedure
- **AND** leave unrelated sections and historical decision records intact

#### Scenario: Documentation is read-only

- **WHEN** Jait verifies a discrepancy in a guide it may read but cannot edit
- **THEN** identify the affected passage and propose a correction without modifying the guide

### Requirement: Decide when to ask the user

Jait and its agents SHALL investigate uncertainty using permitted evidence before asking. They SHALL use judgment for low-risk reversible details within clear intent and authority. They SHALL ask the user before proceeding whenever uncertainty remains about user intent, consequential decisions, self-modification, security or permissions. They SHALL pause only affected work and preserve existing approval requirements.

#### Scenario: An implementation detail is easy to reverse

- **WHEN** the requested output is clear and two equivalent local formatting choices are available
- **THEN** follow the project's established convention without interrupting the user

#### Scenario: A small change has two possible meanings

- **WHEN** the user asks to hide a panel and available context does not establish whether this applies to one view or all views
- **THEN** ask which scope the user intends before changing visibility even though either edit is reversible

#### Scenario: The target of a consequential action is uncertain

- **WHEN** permitted checks leave two plausible destinations for a deployment
- **THEN** ask the user to identify the destination, continue independent tests and withhold deployment pending applicable approval

#### Scenario: An agent cannot establish sharing permission

- **WHEN** a collaborator requests a private report and the agent cannot verify disclosure authority
- **THEN** ask the authorized user without disclosing the report and keep sharing blocked until permission is established

#### Scenario: A proposed self-change has uncertain security effects

- **WHEN** a workflow optimization might alter when a security check runs and investigation cannot resolve its effect
- **THEN** ask the user about the uncertainty, keep the current workflow active and require explicit approval for any security change
