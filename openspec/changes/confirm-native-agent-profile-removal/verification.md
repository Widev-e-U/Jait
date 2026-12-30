# Saved-agent profile removal verification

## Before implementation

Execution `a4a9eac1-9522-4d7a-a9b7-378396f1638b` on terminal `term-01a2c55f-558c-74fb-bd35-032348b343ba` ran the current deletion and detachment statements in an isolated SQLite fixture. A counted deletion left the target present and detached the owner’s Thread. A foreign deletion matched no rows. Rolling back preserved the owner’s link and the unrelated Thread.

Execution `1feba2db-eb00-4b68-bc28-b017e15fffed` on that terminal passed strict OpenSpec validation.

## Implementation and inspection

The [shared profile store](../../../packages/gateway-rust/src/services/persona_profiles.rs) authorizes removal by owner in the transaction. It confirms the target is gone and the owner's reporting links and Thread references no longer point to it before committing. An unconfirmed write drops the transaction. The [HTTP route](../../../packages/gateway-rust/src/routes/threads.rs) publishes the existing owner profile update only after a committed deletion. The [mounted tool](../../../packages/gateway-rust/src/tools/persona_agents.rs) uses the same store check and returns a private operation failure if the removal cannot be confirmed.

## Runtime cases

The authenticated gateway ran all seven selected cases successfully in execution `1e073358-7bea-454b-a584-55d9c4006d8a` on terminal `term-01a2c53b-25cb-7295-acd9-2fa9cda3a695`. The profile cases checked rollback when a counted deletion retained the profile, reporting and Thread detachment on an authorized retry, a foreign owner's 404, and owner-only publication after commit. The matrix runner exited with an error after the cases ran because two session route inputs changed. Execution `ee5de637-e05c-4b18-b82d-b7e6b8653178` compared the runner's manifest with the current profile inputs and confirmed that those inputs matched the tested snapshot. [Authenticated evidence](../../../.jait/artifacts/bible-acp-edit-01a2bd25/agent-profile-removal-authenticated-evidence.log)

The direct Cargo run in execution `1693f525-207b-47d0-ae2a-64be04bbd5e8` on terminal `term-01a2c577-617d-70dd-8d7e-5a15ed32e4df` passed the mounted removal case with matching inputs. It exercised an ignored deletion, a reinserted profile, each retained owner link, a private database failure, a foreign caller, and the authorized retry. The rollback preserved the profile and both links. On retry the removed profile and owner links were absent. Foreign links and the malformed legacy row were preserved. The first runner compiled the library and stopped at executable selection before running tests in execution `f3edb5b2-c947-406a-993e-40d4f46ed76f`. [Mounted evidence](../../../.jait/artifacts/bible-acp-edit-01a2bd25/agent-profile-removal-mounted-direct.log)
