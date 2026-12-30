# Saved-agent profile verification

## Before implementation

Execution `8e016b90-9b23-4e9f-ba39-3e5321ad836e` on terminal `term-01a2c55f-558c-74fb-bd35-032348b343ba` passed strict OpenSpec validation. An isolated SQLite check in execution `aa583726-eb65-4e25-9215-ffaf5979005a` on terminal `term-01a2c53b-25cb-7295-acd9-2fa9cda3a695` ran the original upsert. A skipped insert returned zero changes without error. A rewritten update returned one change without saving the requested data. The original service used neither check before acknowledging the save.

## Implementation and inspection

The [shared profile store](../../../packages/gateway-rust/src/services/persona_profiles.rs) authorizes the owner and validates the reporting line before writing. It checks the number of affected rows, records any Plan Run pause in the same transaction, and confirms the owner, normalized profile and timestamp before committing. A rejected or mismatched save drops the transaction. The [route and mounted adapter](../../../packages/gateway-rust/src/routes/threads.rs) signal successful saves, wake workers and publish profile lifecycle changes only on the committed path. The profile save continues to reconcile existing schedule links without creating or starting jobs.

## Runtime cases

Execution `8a41b502-0687-4580-ba15-5b01e5829f3c` on terminal `term-01a2c55f-558c-74fb-bd35-032348b343ba` passed formatting, whitespace and strict validation for the umbrella change and all 73 mapped changes. The [audit log](../../../.jait/artifacts/bible-acp-edit-01a2bd25/agent-profile-open-spec-and-map.log) records the current checklist and links.

The focused gateway library batch passed nine cases in execution `79aecf95-26d6-401c-a84c-3fd87ee88bdf` on terminal `term-01a2c577-617d-70dd-8d7e-5a15ed32e4df`. It covered profile creation that could not confirm a stored row, Plan Run pause and restore, mounted saved-agent creation, scheduled project authority and schedule-link reconciliation. The tested source fingerprints remained unchanged. [Library log](../../../.jait/artifacts/bible-acp-edit-01a2bd25/agent-profile-current-library.log)

All six authenticated cases passed in execution `ee26b1b2-c72c-492f-83ed-8d9cb69fc867` on terminal `term-01a2c53b-25cb-7295-acd9-2fa9cda3a695`. They covered reporting lines, owner-only profile notifications, subscriptions, the responsibility webhook, the paired Thread stop and saved-agent history. The runner exited 1 after the tests because two session-stream files changed since the snapshot. Execution `2b1ac427-3536-4e51-86ed-fb08f5270747` on terminal `term-01a2c55f-558c-74fb-bd35-032348b343ba` confirmed that the 21 profile inputs still matched. [Authenticated log](../../../.jait/artifacts/bible-acp-edit-01a2bd25/agent-profile-current-binary.log)

The refreshed execution `35cccdeb-d455-48da-8edf-3cf592bea5e2` on terminal `term-01a2c53b-25cb-7295-acd9-2fa9cda3a695` passed the same six cases and the session-stream case. Its final matrix check exited 1 because the review ledger changed during the run. Execution `c3062d97-0c8a-4c40-a12f-42d03b4a5cae` on terminal `term-01a2c55f-558c-74fb-bd35-032348b343ba` independently confirmed the stable profile inputs, all four applicable live review rows, the API inventory and the native coverage preflight. The broader matrix check still reports drift in two session-stream files and the generated matrix counter. [Refreshed tests](../../../.jait/artifacts/bible-acp-edit-01a2bd25/agent-profile-and-session-binary.log) · [Live profile audit](../../../.jait/artifacts/bible-acp-edit-01a2bd25/agent-profile-live-matrix-audit.log)
