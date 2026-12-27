## Decision

Use the current turn first. In both steering modes, before a long command, identify the next decision that needs its result and look for another authorized task that does not. Use a short yieldTimeMs for long finite commands. After yield, do that task immediately. For example, while a binary test queues, compare existing digest implementations read-only if the comparison is independent of the test. Keep inputs stable and respect milestone dependencies.

If work crosses turns, use outcome=continue without waitForExecution and name the independent action in nextMessage. Retain the execution IDs for later verification. Once only dependent work remains, summarize what is blocked and why, then use the existing tracked wait. Never start a second copy, poll, invent work or claim a milestone early.

## Alternatives

Shortening the global terminal yield only saves the initial tool delay and creates extra receipts for short commands. Waking every parked loop periodically spends turns on genuine dependencies and risks duplicate work. Leave the scheduler and queue intact.

## Risks and evaluation

Instructions alone cannot guarantee model behavior. Replay the same queued-build task with and without a separate review task. Compare useful actions before completion, time parked while actionable, duplicate commands and turns consumed. Count a completed review with findings as useful, not a status update. If premature waits persist, evaluate an explicit dependency field separately with backwards compatibility for old clients.
