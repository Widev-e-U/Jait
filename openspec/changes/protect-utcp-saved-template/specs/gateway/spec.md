## ADDED Requirements

### Requirement: Preserve custom saved request templates
A plain UTCP replacement SHALL reject a matching saved template outside the plain GET subset before requesting consent and again under the commit lock.

#### Scenario: Existing custom headers
- **WHEN** an authenticated owner proposes a plain replacement for a manual with custom headers
- **THEN** no prompt is opened and saved bytes remain unchanged

#### Scenario: Changes after approval
- **WHEN** the saved template acquires custom headers while an approved replacement waits for the lock
- **THEN** validation declines the candidate and preserves the changed file

#### Scenario: Unrelated manual
- **WHEN** only another manual has custom headers
- **THEN** the unchanged plain target remains eligible after individual approval and no write occurs
