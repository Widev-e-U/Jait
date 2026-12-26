## Why
Long runs need a way to ask questions safely, understand context growth, recover progress and check what a conclusion rests on after the run ends.

## What Changes
- Extend frozen question branches to workers and prevent tool use.
- Derive recovery checkpoints and evidence from recorded events. Measure context at request assembly.
- Surface decisions needing review and export independently checkable reports.

## Capabilities
### New Capabilities
- `run-supervision`: supervise and review chats and workers.

## Impact
Rust chat, thread history, assessments, typed web client and UI. Existing sessions remain readable. No production cutover.
