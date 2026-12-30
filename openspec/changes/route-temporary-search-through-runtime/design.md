## Context
The route is outside the private chat memory module.
## Decisions
Re-export search_temporary inside the crate. Keep the module private to avoid exposing unrelated memory operations. Change only the caller path.
## Risks
Concurrent route changes may supersede this fix. Check the call site immediately before editing. Revert the two path edits together if superseded.
Read both COUNT results as signed 64-bit SQLite integers. Preserve each query, expected count and byte scan.
