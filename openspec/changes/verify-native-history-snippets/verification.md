# Search source verification

Inspections `4ca03f94-582c-4bee-a768-1fba77ad16cc` and `7506c64a-f7ff-46ea-9e63-07da8f0941d2` checked the search joins, rendered tool preview and index triggers. The first fixture in `9fe466bb-be34-4c29-98ab-0c12c1de69bf` omitted the explicit rowid column list. No assertion ran. After that correction, execution `d1374963-d09e-40da-87b9-1158f98bbc4a` confirmed [ten source inputs](../../../.jait/artifacts/bible-snippets-01a2bd25/before.sha256) and ran the [extracted SQL](../../../.jait/artifacts/bible-snippets-01a2bd25/queries.py) in memory. Both [original queries](../../../.jait/artifacts/bible-snippets-01a2bd25/old.log) matched synthetic obsolete text after deliberately replacing the index bodies. This reproduces the effect of an inconsistent index. It does not show that normal edits leave an index inconsistent.

Execution `3546b512-7a21-440a-b9f8-34d89992a141` on `term-01a2c1d7-2279-7d9c-bd90-51974e7e0a29` passed [strict OpenSpec validation](../../../.jait/artifacts/bible-snippets-01a2bd25/strict.log) before implementation.

## Comparison before application

Execution `c87ee010-0ba4-4bb0-af0a-cf6470a4d0ad` checked applicability of the [two-file proposal](../../../.jait/artifacts/bible-snippets-01a2bd25/search.patch). The [proposed statements](../../../.jait/artifacts/bible-snippets-01a2bd25/new.log) eliminated both stale-only matches and kept the current record in each mixed query, including with a one-result limit. The current row and index must agree on source ID, parent, role or kind, timestamp and indexed text. Activity comparison uses a single space before a nonempty payload as in the indexing trigger. Both filters precede ordering and the per-source limit. Authorization remains in the same read transaction. No data is rewritten. An inconsistent index may omit a current result until repaired and this read check cannot verify erasure.

Execution `564d073f-3e79-400f-83f7-1a182f3a74bc` on `term-01a2c1d8-5a44-742d-abab-06725f4faecd` passed the [Rust comparison](../../../.jait/artifacts/bible-snippets-01a2bd25/compare.log). The [isolated probe](../../../.jait/artifacts/bible-snippets-01a2bd25/check.py) compiled both services with the migrated fixture and the proposed mounted adapter against cached dependencies. Original search returned three obsolete previews. The proposed adapter excluded them and wrong-parent entries from the message and data, retained current text with a one-result limit and returned the expected payload and exact trace. This bypasses registry dispatch.

Execution `0e337997-da2e-4c02-b7e9-dc5cc15000b6` detected concurrent changes before application. Inspections `33b489ec-63e5-47d5-8f56-3c2a5ccd825a`, `19337d94-bc58-492d-8585-85af611fbcda` and `5a1cf39c-a4c8-48d3-adf7-75f719f4555a` traced the changes to email confirmation through chat questions. Execution `4633d32a-1968-4edd-a408-db29916ab9bf` checked [six revised inputs](../../../.jait/artifacts/bible-snippets-01a2bd25/mail.sha256), 80 focused and 123 broader paths. The two patch targets were unchanged.

## Applied search checks

Inspections `8dbb7eea-fd77-4ddb-aa53-fd3289fbd88f`, `463a55d0-a187-4550-88fd-69bb97ebbc56`, `e14b494d-3725-4908-8ecc-fe380942b4c3` and `aab1b279-8b29-4f3e-8c1b-ac56d38da455` identified a further concurrent change to personal chat consent handling. The search patch does not touch that code. Execution `a5123d36-8ffb-4c40-9edd-ddbb9a5c0a28` on `term-01a2c1c6-072b-7dc8-9580-753a0b31b06d` verified the patch digest, applied the two files, checked reverse applicability, whitespace and formatting and verified [the applied inputs](../../../.jait/artifacts/bible-snippets-01a2bd25/live.sha256). The [applied search comparison](../../../.jait/artifacts/bible-snippets-01a2bd25/live.log) passed. This probe uses the real service with a local adapter and cached dependencies. Gateway registration and contracts remain separate checks.

## Mounted search

The [serial gateway library run](../../../.jait/artifacts/bible-acp-edit-01a2bd25/mounted-regressions-serial.log) passed all 51 selected tests. Execution `f85204c7-5eb4-494b-bae4-79c72b87269a` confirmed Cargo exit zero and matched all 15 selected inputs before, after, and against the working tree.

The current-index-source test passed through the native history registry. It rejected stale previews and preserved valid matches under the configured result limits. The Rust history and conversation contracts are tracked separately.

## History contract

The [direct Rust history suite](../../../.jait/artifacts/bible-acp-edit-01a2bd25/owner-profile-history-contracts.log) passed all 16 cases. It verified owner, Thread and session filters, indexed result ordering, insert/update/delete effects and preview boundaries. The mounted registry case above covers stale message and Thread sources. Other suites in the same execution had separate failures.
