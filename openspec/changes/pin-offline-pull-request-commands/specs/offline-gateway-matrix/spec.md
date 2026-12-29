## ADDED Requirements

### Requirement: Preserve pull request checks in a disconnected runner
The runner SHALL supply checked read-only Git and forge commands only to the exact pull request test that needs them, with no external network access or executable writable mounts.

#### Scenario: Exercise conflict resolution
- **WHEN** an authorized owner selects the incoming change after preview
- **THEN** the test verifies the conflict sides and the resulting file in the local bare repository and retains the other user's denial

#### Scenario: Exercise the stacked action
- **WHEN** the owner approves the requested actions
- **THEN** real Git commits and pushes reach only the local test repository and the simulated pull request becomes visible after creation

#### Scenario: Reject substitutes
- **WHEN** the fixture path, command bytes or test identity changes
- **THEN** the runner rejects the substitute or withholds the command and grants no evidence for the affected test
