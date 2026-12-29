## Why

The unmounted UTCP manual stage checks the caller's cancellation flag before prompting and when it consumes a decision. A request can still remain pending after its caller cancels.

## What changes

Resolve a canceled stage through the existing consent queue and stop it before returning a proposed manual. Keep the candidate in memory and cover cancellation before, during and after a decision in disposable tests.

## Impact

Keep public UTCP manual writes disabled. A future writer requires a fresh saved-owner check under its commit lock.
