## Context
The management handler currently treats the remaining actions as create or update after handling read and delete operations.

## Decisions
Check the five exact action strings after inspection and authentication guards. Reject missing and non-string values through the same path. Avoid echoing input. Use a recording port to check for reads as well as writes.

## Risks
Keep the action list aligned with tool metadata. Direct tests do not establish which calls pass registry validation.
