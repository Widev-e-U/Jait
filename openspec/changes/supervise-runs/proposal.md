## Why
Long runs need a way to ask questions safely, understand context growth, recover progress and check what a conclusion rests on after the run ends.

## What Changes
- Preserve the original mobile attachment-to-microphone gap and bring the actions menu equally close to the microphone in chat and thread composers. Keep the paperclip, microphone and three dots at their original 16 px size. Center the three dots in their button, including when the menu is open.
- Move run review into chat and thread actions. Open isolated questions alongside the source and offer recovery where work stops.
- Extend frozen question branches to workers and prevent tool use.
- Derive recovery checkpoints and evidence from recorded events. Measure context at request assembly.
- Surface decisions needing review and export independently checkable reports.

## Capabilities
### New Capabilities
- `run-supervision`: supervise and review chats and workers.

## Impact
Rust chat, thread history, assessments, typed web client and UI. Existing sessions remain readable. No production cutover.

## Failure visibility
Distinguish provider disconnects, timeouts and gateway failures in saved errors. Keep review in the actions menu without a dedicated composer row.
