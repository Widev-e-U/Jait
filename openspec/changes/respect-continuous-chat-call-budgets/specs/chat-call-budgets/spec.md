## ADDED Requirements

### Requirement: Respect the active chat tool allowance

The Rust gateway SHALL reserve direct and batch work against the configured allowance before dispatch and permit nested work only within the remainder, respecting the distinction between continuous and bounded runs.

#### Scenario: An authorized continuous chat crosses a checkpoint

- **WHEN** a settings-backed chat receives more tool requests after a checkpoint within its current round allowance
- **THEN** continue automatically, track cumulative usage and deliver the final answer and its normal notification once
- **AND** avoid premature completion or a request to click Continue

#### Scenario: Nested and direct work share a limit

- **WHEN** a round reserves calls or batch steps and asks to run nested tools
- **THEN** allow only the remainder and keep the original owner and permissions
- **AND** reject an excessive direct batch before executing any of it

#### Scenario: A bounded chat reaches a hard limit

- **WHEN** a bounded turn has consumed its tool allowance
- **THEN** deny further tool work across rounds
- **AND** when the configured final round ends with tool calls preserve the continuation flag in live delivery and replay, suppress a completion alert and allow the next user message
