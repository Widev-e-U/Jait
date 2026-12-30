# Design

[The native routes](../../../packages/gateway-rust/src/routes/reminders.rs) authenticate before dispatch. [The application](../../../packages/gateway-rust/src/runtime/application.rs) supplies a project service for the sidebar and target lookup. The session lookup uses the local database. [The reminder service](../../../packages/gateway-rust/src/services/reminders.rs) scopes an edit by the reminder owner but stores supplied IDs directly.

Use the current authenticated owner, never a body field. For a patch, reject a missing or foreign reminder before inspecting any target, then retain content and status validation. Normalize supplied links once and check project before session. Apply the same existing owner rule even for shared targets. Allow an owner to clear either link or change unrelated fields without validating omitted legacy associations.

Keep injected project and session ports authoritative for their respective external targets and preserve the existing creation call order. Distinguish the mounted native project service from an injected service. For native lookups, use one database worker operation and SQLite transaction for owner and target checks and the write. Recheck a patch's reminder in the transaction. No awaits or external callbacks in that transaction. Report storage errors through the current failure response. Preserve the deterministic clock used in route contracts and leave the general storage service's internal semantics intact.

[The TypeScript route](../../../packages/gateway/src/routes/reminders.ts) checks supplied targets at creation but has no matching edit checks. Keep parity scenarios for ordinary requests and test the targeted denial directly on Rust. Validate the final state through an independent read, including the other fields of rejected edits.

The [Rust HTTP contract](../../../tests/contract/tests/gateway_rust_reminder_http.rs) asserts the authenticated owner passed to the injected session port. It compares the full call arguments, public responses, call order and stored rows with the reference fixture.
