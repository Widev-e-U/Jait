## ADDED Requirements

### Requirement: Isolate thread fixture scratch files
The thread fixture SHALL direct gateway temporary workspaces to the existing disposable area outside the simulated project.

#### Scenario: Explicit question with a selected provider
- **WHEN** an authenticated owner sends an explicit ask on a question fork in the offline binary fixture
- **THEN** the selected fake provider returns its answer and the stream completes without creating a provider request log in the project
