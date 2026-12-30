## 1. Specify

- [x] 1.1 Inspect the shared local project checkpoint and undo entry points.
- [x] 1.2 Pass strict validation before changing checkpoint storage.

## 2. Implement

- [x] 2.1 Bind the saved checkpoint to the last successful tracked write.
- [x] 2.2 Verify current content before undo and report per-file conflicts.

## 3. Verify

- [x] 3.1 Run authenticated recovery, conflicting write, deletion, batch and denied access scenarios.
- [x] 3.2 Inspect ownership and file boundaries and update the decision map.
