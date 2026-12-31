## ADDED Requirements

### Requirement: Recheck the account owner's saved tool restrictions

The Rust gateway SHALL check the authenticated owner's saved tool restrictions before preparing and dispatching a project tool call. It SHALL refuse the call when the tool or a required component is disabled in current settings or the active turn policy. The check SHALL take precedence over Full Access, cached approval and scheduled authority. The gateway SHALL refuse the call when the settings cannot be read or decoded.

#### Scenario: An owner disables a tool during an approval wait

- **GIVEN** a project tool call in an active Chat is waiting for individual approval
- **WHEN** the owner disables the tool in account settings and the pending action is approved
- **THEN** the gateway refuses the call before dispatching its effect
- **AND** an enabled tool with the required authority remains available

#### Scenario: A held turn or scheduled call has an older tool list

- **GIVEN** a bound project executor has a turn tool list that enabled the action
- **WHEN** the owner disables that action before its Full Access or scheduled dispatch
- **THEN** the gateway refuses it using current account settings
- **AND** a permitted alias or compound tool does not dispatch the disabled component

#### Scenario: A batch or reviewed browser action gains a restricted step

- **GIVEN** a tool checks existing component policies before performing a batch or a reviewed browser action
- **WHEN** the owner disables a required component before its effect begins
- **THEN** the gateway refuses the affected effect
- **AND** a batch stops with the results of any earlier completed steps

#### Scenario: The administrator explicitly enables the tool

- **GIVEN** a saved tool restriction has persisted independently of a turn and its provider
- **WHEN** the same account owner explicitly enables the tool and a new turn starts
- **THEN** the gateway applies the updated account policy along with all applicable tool and approval checks
- **AND** a separate account cannot change the first owner's policy through its own settings

#### Scenario: The current account settings cannot be verified

- **GIVEN** a project tool call was otherwise within the turn's scope
- **WHEN** reading or decoding the bound account's current tool restrictions fails
- **THEN** the gateway returns a stable refusal before dispatch and does not expose storage details

#### Scenario: A legacy account has no tool restrictions configured

- **GIVEN** the account's existing settings leave the tool policy unset
- **WHEN** the account makes an otherwise authorized project tool call
- **THEN** the gateway applies the existing empty restriction list and the remaining authorization checks

### Requirement: Preserve project authority through the policy read

When the gateway reads the saved account tool policy for dispatch, it SHALL confirm any bound project effect authority after the read and before starting the effect.

#### Scenario: Project authority is revoked during the final account settings read

- **GIVEN** a project tool call has passed its project authority check and is reading the saved restrictions for dispatch
- **WHEN** the session loses project authority while the read is in progress
- **THEN** the gateway refuses the call before starting the effect even if the saved policy allows the tool

### Requirement: Preserve account tool policy across preference updates

The gateway SHALL preserve the saved account tool policy when writing unrelated settings. Only an explicit update through the account's existing tool settings controls SHALL replace the stored policy.

#### Scenario: An unrelated preference changes while the stored tool policy is unreadable

- **GIVEN** the owner has a malformed stored tool policy and project tool calls refuse dispatch
- **WHEN** the owner changes a preference without updating the tool list
- **THEN** the gateway saves the preference and preserves the existing policy
- **AND** project tool calls continue to refuse dispatch until the owner explicitly saves a valid tool list
