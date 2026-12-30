## Design

Share the existing descriptor-based opener between review ledger parsing and source fingerprinting. Read each source through one regular-file descriptor and feed each chunk to the existing digest. Keep the per-path digest cache and use the same opener and flags for the ledger.

Use a local synthetic source to compare the new report with the current report for an identical file and after one byte changes. Measure the input allocation separately from fixture creation. Run the existing unsafe-path, symlink, missing-file, and stale-input checks.
