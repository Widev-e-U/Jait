## Scope

Use the existing owner and path checkpoints shared by the gateway-local project routes and native file write and patch tools. Both project ID and owned local surface entry points continue through their existing path and ownership checks. This change covers the gateway-local project review endpoints.

## Approach

Keep the first original text for a continuous sequence of tracked writes and record the length and content digest of the most recent successful write. Read at most the recorded length plus one byte when checking a later write or undo. A conflict leaves the previous checkpoint and filesystem intact so the user can resolve the review. Return the existing backup preview fields. Preserve the existing text write behavior when the preceding content cannot be captured for a new checkpoint. Once an edit has a checkpoint, access errors stop later writes and undo.

During undo, verify the live bytes against the recorded edit while holding the existing gateway checkpoint lock. Restore only a matching edit. An already absent draft can complete without changing the filesystem. If an existing file was subsequently removed, retain the removal and report the conflict. Keep the existing per-file result for batch undo and report conflicts on affected entries. Surface unreadable or unverifiable current contents as a failure and retain the record.

The checkpoint lock serializes tracked writes, acceptance of an explicit review result and undo using this store. Native file tools retain their scoped file operations, consent and path rules. Other filesystem writers have their own synchronization. This checks for observed changes and avoids automatically merging concurrent edits.

## Verification

Run the authenticated project file fixtures with normal writes, native tool edits, repeated write and undo, a later change or deletion, a conflicted draft, and a batch that contains one independently recoverable file. Inspect workspace confinement and owner checks, and verify that the contents and checkpoint remain available after a conflict.

See [Decisions 33 and 34](../define-rust-gateway-product/decisions.md#33-match-project-checkpoints-to-the-risk-of-each-change).
