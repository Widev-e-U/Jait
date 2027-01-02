## Why

A gateway restart can interrupt delivery after an idle chat's terminal result is saved. The previous chat turn has already finished, so interrupted-turn recovery cannot find the missing follow-up. This happens during a local deployment when the gateway closes its terminal dispatcher before the terminal exits.

## What Changes

- Save pending delivery with each eligible terminal receipt. Resume outstanding deliveries through the existing chat admission and selection checks after a restart.
- Retire the pending delivery when the follow-up starts, the active chat accepts the result, or the owner supersedes or stops the work.
- Preserve the existing receipt and client stream formats. Keep unknown process outcomes explicit and require verification before repeating actions.

## Impact

Rust gateway terminal dispatch, private SQLite state and chat restart recovery. No public API change, historical receipt replay or command re-execution.
