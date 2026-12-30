## ADDED Requirements

### Requirement: Run project skill behavior cases against the staged revision

The Rust gateway SHALL let the owner of an active local project request a bounded Jait test of a pending Jait-proposed skill revision. It SHALL read the project’s failing-example and regression cases from the existing project skill directory. It SHALL evaluate the exact staged revision in tool-free model calls with the owner’s configured model. It SHALL compare the replies against project-defined expected results and record the outcome for the current proposal and case set.

#### Scenario: Jait runs the project’s cases before owner approval

- **GIVEN** a pending Chat or scheduled skill proposal and a project case set covering a fix and a regression
- **WHEN** the authorized project owner requests a run with a configured model
- **THEN** run both cases with the exact candidate and their respective prompts while the current skill remains active
- **AND** keep the project’s expected results and Chat history out of the requests
- **AND** expose the case results and the revision they cover in authenticated proposal detail

#### Scenario: A case fails or the test cannot finish

- **WHEN** a case returns the wrong result or the provider cannot complete the run
- **THEN** record the available outcomes without a passing result and let the owner retry
- **AND** preserve the active file and pending review

#### Scenario: The run lacks authority or current inputs

- **WHEN** a foreign caller or project requests a test, its source is restricted, the case file is missing or unsafe, or the proposal or scope changes during testing
- **THEN** refuse the affected request or discard the stale result
- **AND** preserve the active file and prevent cross-project disclosure

### Requirement: Require a current passing run and owner approval to publish a Jait revision

The Rust gateway SHALL require both explicit owner approval and a passing run recorded by Jait for the exact proposed contents and current project case set before it publishes a Jait-proposed or unclassified legacy forward revision. It SHALL preserve the existing review, retry and reversal behavior.

#### Scenario: An untested or stale revision is approved

- **WHEN** the owner requests publication without a matching passing run, the current case file or active base changed, or a more recent run superseded the passing evidence
- **THEN** refuse publication and preserve the original file
- **AND** do not treat a caller-supplied result as Jait test evidence

#### Scenario: The exact candidate passes and the owner applies it

- **WHEN** the owner approves a pending proposal with an applicable passing run and current publication authority
- **THEN** publish the exact tested bytes and preserve the previous revision and the test result for review

#### Scenario: An authorized publication is interrupted

- **WHEN** approval is already stored and a retry is needed
- **THEN** finish recording an already published exact revision or recheck all current prerequisites before changing the active file
- **AND** preserve the existing review of explicit owner proposals and exact restorations
