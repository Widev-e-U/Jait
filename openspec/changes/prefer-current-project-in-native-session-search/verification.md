# Current-project native session search verification

Strict OpenSpec validation passed before the source edit in execution `f1c2908a-92b9-4d13-bd29-72849f57e55c`. Stable formatting and whitespace checks passed in execution `86d1ed27-445a-4218-b5a8-b31939a11ff0`.

Direct inspection confirmed that the native registry passes the execution's chat and owner separately from caller input. Within one read transaction, the mount resolves the caller's own chat and its accessible project only when no explicit target or same-chat restriction applies. Both searches retain the original owner filter. Thread activity enters the preferred project only through a linked chat owned by the caller. The preferred and fallback groups use the existing full-text ranking and timestamp order, share the total result limit and preserve the returned source IDs.

Execution `331c0de0-feb0-4659-96e1-f343f02d2d9c` ran the actual SQL statements on an in-memory SQLite fixture. The checks passed for older current-project matches at a one-row candidate limit, ordering without a verified project, fallback rows and foreign-owner filtering. The mounted Rust scenarios are tracked with the checkpoint rerun in execution `7bc6c877-29f0-466c-841d-1c64d35dae80` on terminal `term-01a2be2e-6881-7265-ae1b-cfb7989c62b0`.

The combined Rust batch exited successfully with 28 passing tests and one unrelated Bun differential ignored. The mounted search test verified older same-project messages and linked worker activity rank first within a two-row limit, other matches fill the remaining slots, exact chat and thread filters take precedence, and unverified or absent projects use the existing order. It also checked restricted workers, foreign-owner filters and ignored caller-supplied owner or project preferences.
