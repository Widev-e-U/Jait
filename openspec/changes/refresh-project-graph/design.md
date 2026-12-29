Compare Git state at build start and on status reads. Keep readiness separate from freshness. Allow users to opt in to periodic refresh for the open project only. Reuse the existing local build endpoint and output cache. Count successful tool lookups by owner, project and session in memory. Never log query text. Guide agents to verify source and retain consent.

## Operating behavior
Open the project’s Code graph tab and build the initial index from the options menu. With the managed Rust gateway, the panel checks status about every 30 seconds while visible and idle. Enabling Auto-refresh while open immediately refreshes a known stale index. Closing the panel stops future checks. A build already underway can finish. Failed builds require manual retry. Rebuilding invalidates prepared GraphRAG data.

The revision combines Git HEAD with the list of changed files and their sizes and modification times. It excludes ignored files and can miss edits that preserve both size and timestamp. Unsupported paths or failed Git checks yield unknown freshness. Graphify uses its existing code-only extract command and stable output directory. Jait skips unchanged revisions and does not guarantee per-file incremental extraction.

The status tool and panel report successful codegraph.query and codegraph.path calls since gateway start, including calls dispatched through nested tools. Session counts measure distinct calling sessions, not unique agent profiles. Browser queries and status checks do not count. Restarting the gateway clears the totals.
