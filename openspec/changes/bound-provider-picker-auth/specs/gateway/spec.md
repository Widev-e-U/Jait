## ADDED Requirements

### Requirement: Bounded sign-in checks in provider lists
The provider list SHALL include immediately available sign-in results while limiting how long it waits for background checks. It SHALL preserve account ownership, probe isolation and the distinction between an unknown result and an explicit sign-out.

#### Scenario: An installed provider answers promptly
- **WHEN** a signed-in or signed-out agent answers while the provider list is being assembled
- **THEN** the first list includes that sign-in state and a signed-out provider requires login

#### Scenario: Several providers have slow checks
- **WHEN** the wait budget for a batch expires
- **THEN** the list returns without treating a timeout as a sign-out
- **AND** completed checks remain usable by later requests without starting duplicate probes

#### Scenario: A provider changes owners
- **WHEN** a provider is replaced or transferred during a list request
- **THEN** the listing excludes the original adapter and its sign-in result
