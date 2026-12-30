## Why
A create approval could become an update, or an update could recreate a deleted manual, even when ownership stays constant.

## What Changes
Exercise both transitions and duplicate rows in the staged lock regression. Keep public writes disabled.

## Impact
Only the Rust test and evidence change. Preserve consent, scope and network controls.
