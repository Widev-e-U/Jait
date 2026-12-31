## Why
HEAD reaches creation validation on repository todo and proposal lists. These private responses also lack explicit cache controls.
## What Changes
Route HEAD with GET and prevent storage of successful and denied reads.
## Impact
Both repository list aliases in Rust. Keep write contracts and ownership checks intact.
