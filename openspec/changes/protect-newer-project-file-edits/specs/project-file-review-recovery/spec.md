## ADDED Requirements

### Requirement: Preserve newer work when undoing local project edits

The Rust gateway SHALL track the last successful gateway write for a gateway-local project review checkpoint. It SHALL verify that the current file still reflects that edit before restoring the original contents or removing a new draft. It SHALL report conflicts without overwriting newer changes or discarding their checkpoint.

#### Scenario: An unchanged reviewed edit can be reversed

- **WHEN** an authorized user undoes an edit that still matches the latest tracked write
- **THEN** the gateway restores the first original contents or removes the draft created by that edit
- **AND** repeated tracked writes retain the original checkpoint while their current contents remain verified

#### Scenario: A file changes after the tracked edit

- **WHEN** a later write, including a change to non-text bytes, or deletion is detected before undo or before the gateway advances the checkpoint
- **THEN** the gateway reports a conflict and leaves the current filesystem state and checkpoint intact
- **AND** an already absent draft may be settled without touching the filesystem

#### Scenario: A batch includes an unrelated recoverable edit

- **WHEN** some but not all authorized files still match their tracked edit
- **THEN** the gateway restores the matching files and reports the conflicted paths individually
- **AND** a missing or unauthorized checkpoint provides no access to the file or saved contents
