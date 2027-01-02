## Context
Blocked status describes a dependency. Cancellation is tracked separately by delivery state.

## Decisions
Include blocked owners in review scheduling alongside the coordinator. Bind blocked criteria separately from active ones so a status transition invalidates prior tool admission. Show the reason only to the owner and coordinator. Keep ordinary restart handling separate from blocker verification.

## Risks
Repeated checks could retry unchanged work. Keep idle decisions, cooldowns and stop checks, and direct the worker to verify changes first.
