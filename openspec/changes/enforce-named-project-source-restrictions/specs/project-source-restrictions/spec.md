## ADDED Requirements

### Requirement: Persist an owner-authorized named source restriction

The Rust gateway SHALL bind a standing restriction for a named project file or directory to the authenticated administrator and the resolved source in an authorized project. It SHALL preserve the restriction across account preference changes, sessions and provider changes. Only an explicit change from an authorized administrator SHALL alter the standing restriction.

#### Scenario: An administrator names a source in an owned project

- **GIVEN** the administrator has current authority over an identifiable project source
- **WHEN** the administrator explicitly restricts future reads of that source
- **THEN** the gateway records the restriction for that account and source
- **AND** the rule is still in effect after a gateway restart or provider switch

#### Scenario: An unrelated request would benefit from the source

- **GIVEN** an administrator saved a standing restriction
- **WHEN** a later task implies a read of the source or another account edits its own settings
- **THEN** the gateway retains the original restriction
- **AND** the later task does not grant access

#### Scenario: Project authority changes before a new source can be saved

- **GIVEN** an administrator selects a source for a new or replacement restriction in an owned project
- **WHEN** ownership or the authorized source binding changes before the gateway applies it
- **THEN** the gateway refuses to save the selected source
- **AND** existing rules remain in force

### Requirement: Apply the current restriction to project reads

The gateway SHALL enforce the current restriction before reading a restricted source for a tool, search result or automatic agent context. Equivalent references to a restricted source SHALL be subject to the same restriction. The gateway SHALL preserve authorized reads whose sources it can verify are outside the restriction.

#### Scenario: A combined or indirect tool reaches the restricted file

- **GIVEN** the owner has restricted a project file
- **WHEN** an agent requests the source through a file tool, alias, combined reader or batch step
- **THEN** the gateway refuses the restricted read before returning file content
- **AND** an authorized neighboring file remains readable

#### Scenario: A broad search or pinned source includes a restricted file

- **GIVEN** a project file has been indexed or pinned before the owner restricts it
- **WHEN** the gateway searches through the agent tool or an authenticated local project or surface request, or assembles agent context
- **THEN** it excludes the restricted source and its search excerpts
- **AND** a permitted neighboring result remains available when the gateway can verify its scope

#### Scenario: A configured instruction file is restricted before the next turn

- **GIVEN** the gateway's owner configured a local instruction file and later restricts that source
- **WHEN** the gateway assembles the next native or provider prompt
- **THEN** it excludes the file before reading its contents, including when a configured path resolves to the same source
- **AND** independently authorized project instructions remain available

#### Scenario: Managed skill discovery encounters a restricted source

- **GIVEN** a managed skill has a project-backed instruction file and the owner has restricted its source
- **WHEN** an authenticated skill route, automatic routing or a pinned selection can discover that skill
- **THEN** the gateway checks the current rule before reading the file or reusing its cached metadata
- **AND** the restricted candidate supplies no description, path or instructions for display, ranking or prompt assembly
- **AND** independently authorized skills retain their existing enabled and invocation rules

#### Scenario: A selected skill becomes restricted while ranking is in flight

- **GIVEN** a skill candidate was permitted when routing began
- **WHEN** a current named rule takes effect before the gateway opens the selected instruction file
- **THEN** prompt assembly checks current source identity and omits the restricted instructions, including an alternate reference to the same file
- **AND** continuing the turn can still use independently authorized selected skills

#### Scenario: An index still names a newly restricted source

- **GIVEN** project search has an index entry for a file that has since been restricted
- **WHEN** an agent requests a filename match or content match
- **THEN** the gateway checks current policy before the candidate can appear or be read
- **AND** an index built before the restriction does not grant access

#### Scenario: An ignore file is a restricted source

- **GIVEN** a project search uses ignore files to determine which paths it can include
- **WHEN** the current policy restricts an ignore file
- **THEN** search does not read that file
- **AND** search refuses the affected scope if it cannot preserve the existing exclusions

#### Scenario: An edit needs the current content of a restricted file

- **GIVEN** the owner has restricted a file that a native patch or backed-up write would read
- **WHEN** the edit is dispatched, including from an approved batch
- **THEN** the gateway refuses the read before matching patch text, capturing or verifying a checkpoint, or changing the file
- **AND** an edit of an authorized neighbor follows the existing checkpoint behavior

#### Scenario: A local project or running filesystem surface requests a restricted file

- **GIVEN** the owner has restricted a file in an authorized local project after opening its filesystem surface
- **WHEN** the authenticated project or surface request reads text, previews the file or downloads it
- **THEN** the gateway checks the current rule and refuses a restricted file or equivalent reference before returning bytes
- **AND** permitted neighboring files still follow the existing response formats and size checks

#### Scenario: A local project or surface requests metadata for a restricted source

- **GIVEN** an authenticated owner restricts a named source after opening a local project filesystem surface
- **WHEN** an authorized project or surface request lists a directory or asks for file details
- **THEN** a directory listing omits restricted entries and a direct metadata request for a restricted source or equivalent reference is denied
- **AND** an allowed neighbor keeps its existing directory entry or metadata response
- **AND** access to another account's project or surface still requires that account's authority

#### Scenario: A local project write needs to read a restricted file

- **GIVEN** a write through the authenticated local project or surface would capture or verify a checkpoint for a restricted file
- **WHEN** the write resolves the live file
- **THEN** the gateway refuses the read before changing the file or its checkpoint
- **AND** an allowed neighboring write can still create or verify its checkpoint

#### Scenario: Review or undo needs the current version of a restricted file

- **GIVEN** an authorized edit created a checkpoint before the owner restricted the file
- **WHEN** an authenticated local review requests live contents or a single or batch undo needs to verify the current version
- **THEN** review reports the restriction without returning current bytes and includes the saved checkpoint under existing permissions
- **AND** undo leaves the restricted file and its checkpoint intact while permitted files in the same batch can still be restored

#### Scenario: An attachment source is restricted before review

- **GIVEN** an Outlook draft attachment is sourced from an owned local project
- **WHEN** the source is already restricted, including when the same file was renamed
- **THEN** the gateway refuses to read it for review and does not present its size or digest
- **AND** Outlook receives no attachment data

#### Scenario: An attachment source becomes restricted while an upload is held

- **GIVEN** an Outlook review used an authorized local project file
- **WHEN** the owner adds a restriction before the approved upload dispatches
- **THEN** the gateway refuses to read or transfer the file under the current restriction
- **AND** an allowed neighboring file that passes the existing approval and digest checks can still be uploaded

#### Scenario: A Git change report needs a restricted working tree source

- **GIVEN** an authenticated owner has restricted a live file in an authorized local Git working tree
- **WHEN** a status, patch, statistics or file-diff request would inspect that source, including after a rename
- **THEN** the gateway prevents access to the source before reading it
- **AND** if the operation cannot verify exclusion of the source, it refuses the affected operation before dispatching the working tree read

#### Scenario: A Git comparison uses authorized saved versions

- **GIVEN** the owner has authority to compare two saved Git versions
- **WHEN** the comparison can be served without reading any restricted source
- **THEN** the gateway preserves the authorized comparison and its existing response

#### Scenario: A restricted Git working tree patch would reach a model

- **GIVEN** the owner asks the gateway to generate a commit message using live project changes
- **WHEN** current restrictions prevent preparing the patch or take effect before the patch is submitted
- **THEN** the gateway refuses an affected working tree read
- **AND** it does not send a patch it cannot verify under current restrictions to the model

### Requirement: Enforce named source restrictions at execution boundaries

The gateway SHALL recheck standing source restrictions and current authority before dispatching scheduled, queued, delegated or individually approved work. A broader grant or prior approval SHALL preserve the restriction. The gateway SHALL refuse an affected operation when its execution route cannot enforce the current rule.

#### Scenario: A task waits while the owner restricts its source

- **GIVEN** a queued, scheduled or approved task could read the source
- **WHEN** the owner restricts it before the task dispatches
- **THEN** the gateway reevaluates the source under the current restriction
- **AND** it prevents a read even if the earlier authorization remains valid

#### Scenario: A running paired filesystem surface cannot verify a source restriction

- **GIVEN** a paired filesystem surface is running for an authenticated owner with a current project and device grant
- **WHEN** a folder listing, file detail or text read could reach a source the owner has restricted and the device cannot prove exclusion
- **THEN** the gateway refuses the read before dispatch to the device
- **AND** a previous device or folder approval does not override the restriction
- **AND** an authorized request with verified source access can still use the existing surface

#### Scenario: An approved paired tool can reach a restricted source

- **GIVEN** a paired device tool is authorized for the current owner and session
- **WHEN** a file, search or terminal tool could reach a source the owner restricts before device delivery
- **THEN** the gateway checks the current rule at device delivery through both folder-aware Chat and explicitly targeted tool calls
- **AND** if the gateway cannot verify source exclusion it withholds the request and identifies the restriction without disclosing file contents
- **AND** a permitted call with verifiable source access retains its existing device and project scope

#### Scenario: A paired Outlook attachment would read a restricted source

- **GIVEN** a paired provider can request an Outlook attachment upload from its granted project
- **WHEN** the current owner rule restricts a source the transfer could read and the gateway cannot verify exclusion
- **THEN** the gateway refuses the affected read before device delivery, even if the owner previously approved the upload
- **AND** it rechecks the owner rule on each chunk and before uploading assembled bytes
- **AND** an authorized upload whose source access the gateway can verify keeps the approved account, project and path

#### Scenario: Paired Git inventory cannot verify source exclusion

- **GIVEN** an authenticated owner requests Git inventory for a registered device and a current owned project root
- **WHEN** a current named source restriction applies and the gateway cannot verify that the device operation excludes the source
- **THEN** the gateway withholds the inventory request or any remaining legacy inventory command before device delivery
- **AND** if the restriction takes effect while a reply is pending, the gateway discards the reply without returning repository data
- **AND** authorized inventory keeps its existing result for both current and legacy devices when source access can be verified

#### Scenario: Paired device metadata cannot verify source exclusion

- **GIVEN** an authenticated owner can browse a paired device or can manage a project whose root is on the device
- **WHEN** the current owner restriction prevents verifying source exclusion for a roots request, directory listing or automatic project root probe
- **THEN** the gateway withholds the affected device request and rejects an affected reply if the rule changes after dispatch
- **AND** interactive browsing returns a policy reason without names or contents, and an automatic root probe keeps the project's unreachable status
- **AND** authorized browsing and probes retain their existing responses when source access can be verified

#### Scenario: A local filesystem watch can observe a restricted source

- **GIVEN** a local filesystem watch belongs to an authenticated owner and a running project surface
- **WHEN** a current named source restriction applies to metadata the watch can observe, including a change the watch already queued
- **THEN** the gateway enforces the rule before starting or continuing an affected read and before delivering a file change notification
- **AND** if current source exclusion cannot be verified, the affected operation is refused without disclosing the source name or other metadata
- **AND** a permitted watch keeps its existing surface and session scope

#### Scenario: An approved local terminal command cannot exclude a restricted source

- **GIVEN** a local agent terminal command has an existing grant or a completed approval
- **WHEN** a current named-source restriction applies at dispatch and the local execution route cannot prove that it excludes the source
- **THEN** the gateway refuses the command before opening a shell or launching a process
- **AND** the denial identifies the policy without returning command output or source metadata
- **AND** a separately authorized owner without the restriction retains the existing command and tracking behavior

#### Scenario: An idle terminal remained open while the owner restricted a source

- **GIVEN** the agent can select a previously authorized idle local terminal
- **WHEN** a rule now prevents the shell from receiving an affected command
- **THEN** the gateway checks the current rule before dispatch and sends no new command to the shell
- **AND** authorized inspection or cancellation of existing tracked work still follows the terminal's owner and session scope

#### Scenario: A local provider process cannot exclude a restricted source

- **GIVEN** an authenticated owner selects a gateway-hosted provider for a chat, worker or utility operation with local project access
- **WHEN** a current named-source rule applies and the process cannot prove that it excludes the source
- **THEN** the gateway refuses to launch or reuse that process for the operation
- **AND** the denial identifies the policy without returning provider output or source metadata
- **AND** independent authorized owners and operations that can verify source exclusion retain their existing provider behavior

#### Scenario: A source becomes restricted before the local provider receives its prompt

- **GIVEN** an authorized provider session is being prepared or resumed for an operation with local project access
- **WHEN** a named-source restriction takes effect before prompt submission and the gateway cannot exclude the source
- **THEN** the gateway withholds the prompt and further gateway tool access for that operation
- **AND** it settles any affected session process through the existing owner and session lifecycle
- **AND** the saved provider selection and authorized chat or workflow state remain available

#### Scenario: An execution route cannot prove that the source is excluded

- **GIVEN** a terminal, provider or paired-device operation can reach a restricted source
- **WHEN** the gateway cannot enforce the restriction on that route
- **THEN** it refuses before admitting the affected operation
- **AND** it gives the owner a reason without disclosing the source's content
