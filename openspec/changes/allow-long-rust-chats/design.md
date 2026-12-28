## Decisions

Remove aggregate admission checks from all append paths, including terminal settlement and command notices. Keep the current transaction, ownership and lifecycle checks. Preserve command notices beyond the previous display cutoff. The separate retention rule for command output files stays unchanged. Stream counts remain useful for cache repair and diagnostics, with no admission threshold.

Read the journal using SQLite cursors. Rebuild display messages one turn at a time and keep the existing paged reader and incremental projection paths. Preserve the raw stream for reconnect and recovery, including rollback markers. Keep stable message IDs and timestamps for checkpoints.

Separate model input from persistent history. Retain a recent window of complete exchanges when older content would consume the request budget. Mark omissions, use valid saved summaries where possible and keep historical tool IDs for duplicate protection. Reserve half the request budget for incoming content, tool schemas and the response when trimming history. Keep per-event and provider request bounds.

## Trade-offs

Full repairs and integrity checks still take time proportional to history. Payloads leave memory as the cursor advances. Message IDs, tool IDs and discarded provider attempt IDs still take space proportional to the number of records they identify. The database grows with use. No background deletion or new disk quota is introduced.
