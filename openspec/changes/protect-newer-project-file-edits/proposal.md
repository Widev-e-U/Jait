## Why

Local project write and patch operations keep the first contents for the review panel. The undo endpoints restore those contents even when a later change is present. That can discard unrelated work or recreate a file someone removed.

## What changes

- Record the content written by the gateway alongside each local review checkpoint.
- Verify that undo still applies to that edit. Retain the checkpoint and report a per-file conflict when the live file is different.
- Preserve the existing review sequence for repeated writes when their checkpoints remain current.
