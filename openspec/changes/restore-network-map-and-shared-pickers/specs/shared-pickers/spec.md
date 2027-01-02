## ADDED Requirements

### Requirement: Consistent choice controls

Jait SHALL use its shadcn controls for application dropdowns and suggestions across the shared web interface.

#### Scenario: Choosing or resetting a value

- **WHEN** a user opens a choice control with the keyboard, mouse or touch
- **THEN** the themed menu presents the available labels with a visible selection and focus
- **AND** disabled state, reset values, required fields and submitted values are preserved

#### Scenario: Editable speaker suggestions

- **WHEN** someone enters a speaker name or chooses a suggestion
- **THEN** the transcript accepts either input without opening a system menu

#### Scenario: New application dropdown

- **WHEN** new application code introduces a native select or datalist
- **THEN** the shared UI regression check fails

#### Scenario: Inspect resources in the deployed Network page

- **WHEN** a user opens Inspect resource in the locally deployed web app
- **THEN** the shared searchable popover opens with focus in its search field
- **AND** the user can distinguish resources with the same name by address and select the intended resource with the keyboard
