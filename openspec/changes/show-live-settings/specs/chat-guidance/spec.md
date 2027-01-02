## ADDED Requirements
### Requirement: Movable chat
The web guide SHALL offer a shared Select, bounded drag grip and direct return action.
#### Scenario: Open and return
- **WHEN** a person moves chat and opens a page
- **THEN** they can return to the same draft without a side switch
### Requirement: Observe preference changes
The active web chat SHALL show supported live preference updates without issuing another write.
#### Scenario: Successful update
- **WHEN** a live settings call changes a supported preference
- **THEN** minimized chat shows Settings and confirms the value after readback
#### Scenario: Interrupted update
- **WHEN** a person exits or a call is replayed
- **THEN** the result does not reopen Settings

### Requirement: Direct settings discovery
External project chat instructions SHALL direct assistants to check advertised settings tools independently of core search and remote UI registration.
#### Scenario: Direct tools available
- **WHEN** core search omits settings but the provider advertises settings_update
- **THEN** the assistant uses the direct tool for an authorized change and the provider maps its name to settings.update
#### Scenario: Restricted chat
- **WHEN** direct settings tools are unavailable
- **THEN** the assistant respects the restriction and does not use a scripted fallback
