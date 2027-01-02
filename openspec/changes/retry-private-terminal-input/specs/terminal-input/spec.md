## ADDED Requirements

### Requirement: Private terminal retry

Jait SHALL ask the owner privately on fresh prompts from the running command and redact all answers from model output.

#### Scenario: Rejected password

- **WHEN** a terminal asks again after the owner has replied
- **THEN** a fresh, empty and masked private form accepts the correction without restarting the command or exposing either answer to the model

#### Scenario: Different prompt

- **WHEN** SSH requests a password followed by a sudo password
- **THEN** Jait distinguishes the two requests and never offers the SSH login password for sudo

#### Scenario: Cancel or exit

- **WHEN** the owner cancels, the request expires or the program exits
- **THEN** Jait clears the request and does not replay the command

### Requirement: Explicit terminal password reuse

Jait SHALL save a reusable terminal password only when the owner opts in, the attempt has not been superseded, and the command exits successfully.

#### Scenario: Corrected password

- **WHEN** the user marks a rejected answer for storage and the terminal asks again
- **THEN** the previous answer is discarded for storage and the retry starts with saving off

#### Scenario: Remember password

- **WHEN** the owner asks to save a password and the command succeeds
- **THEN** a matching request for that owner, project, device, command and prompt offers reuse only after an explicit click

#### Scenario: Verification code

- **WHEN** a program asks for a one-time verification code
- **THEN** Jait offers neither storage nor saved input
