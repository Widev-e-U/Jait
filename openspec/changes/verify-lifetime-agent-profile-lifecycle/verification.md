# Lifetime agent profile verification

## Before adding coverage

Execution `7cb138f9-ce9b-4824-b12d-537bf5bc1e54` on terminal `term-01a2c7ac-5c91-7e75-940f-7ba23b8bed3c` passed strict validation of this change and the product requirements. [OpenSpec log](../../../.jait/artifacts/bible-acp-edit-01a2bd25/lifetime-agent/spec-before-coverage-Baduff.log)

## Implementation inspection

The [template](../../../apps/web/src/lib/agent-templates.ts) supplies three editable text fields to the [new-agent draft](../../../apps/web/src/lib/persona-agents.ts). The [creation flow](../../../apps/web/src/components/manager/agents-page.tsx) saves the profile through the shared client call. The [authenticated route](../../../packages/gateway-rust/src/routes/threads.rs) binds the save to the caller. The [shared profile store](../../../packages/gateway-rust/src/services/persona_profiles.rs) confirms the profile transaction before reporting success. [Schedule reconciliation](../../../packages/gateway-rust/src/services/persona_task_schedules.rs) looks up existing owned jobs to keep valid links. [Shared-settings verification](../share-jait-agent-settings/verification.md) covers the effective account settings used for agent work.

## Initial gateway observation

Execution `12bbe0de-f9dd-4da2-b934-0cf8942679a9` on terminal `term-01a2c793-32fc-72e6-9fe8-52254ba7f18f` passed the lifetime profile reload and migration cases on matching inputs. The startup log showed that the unpaused template draft reached a self-check decision attempt. The run also reports a separate browser-profile consent failure. [Initial run log](../../../.jait/artifacts/bible-acp-edit-01a2bd25/lifetime-agent/isolated-lifecycle-MlKE79.log)

## Before implementation

Execution `d5f84cc7-e113-404f-97e7-727da3f7ded2` on terminal `term-01a2c793-32fc-72e6-9fe8-52254ba7f18f` passed strict validation of the revised pause scenarios before the template began setting the existing pause flag. [OpenSpec log](../../../.jait/artifacts/bible-acp-edit-01a2bd25/lifetime-agent/spec-before-pause-ii8bft.log)

## Verified local profile lifecycle

The template now applies the existing scheduled-work pause. The profile read after restart showed the edited text and saved configuration. Its startup check recorded “Scheduled work is paused.” The [self-check service](../../../packages/gateway-rust/src/services/persona_self_check.rs) reads the owned profile and returns on that pause before collecting decision evidence or calling a model. The isolated fixture retained the owner's disabled-tool and sandbox settings and held no scheduled jobs, job runs, Threads or consent grants. The anonymous save and foreign-account update were denied. The other account's list excluded the profile. [Binary test](../../../packages/gateway-rust/tests/profiles/lifetime_agent.rs)

Execution `a7e3247a-b2d0-4a42-b0f5-62d2a752845e` on terminal `term-01a2c793-32fc-72e6-9fe8-52254ba7f18f` passed the lifetime profile, legacy profile migration and owner-scoped diagnostics cases. The matrix runner exited during its repository-wide review ledger comparison. Execution `934dad18-210b-48d3-bc69-fb9cbdf62cdd` on the same terminal independently confirmed all three case results, the live review ledger difference and matching source fingerprints. [Run log](../../../.jait/artifacts/bible-acp-edit-01a2bd25/lifetime-agent/paused-lifecycle-JjJCjC.log) · [Case report](../../../.jait/artifacts/gateway-rust/matrix-batch-y8b07ru3/report.json) · [Source and result audit](../../../.jait/artifacts/bible-acp-edit-01a2bd25/lifetime-agent/scenario-evidence-tAN3Tb.log)

Execution `f1702a79-bcd3-4b17-aea7-283b161fa85c` on terminal `term-01a2c7b8-cc31-7701-aa2e-a41a92e526f4` passed both template unit tests and the Chromium creation flow. The UI test verified the edited draft and paused save request and captured the saved Profile with Enable scheduled tasks off. [UI test log](../../../.jait/artifacts/bible-acp-edit-01a2bd25/lifetime-agent/rendered-ui-78SIGS/results.log) · [Rendered profile](../../../.jait/shots/lifetime-agent-profile.png)

The pending watch scenario requires an offline device to reconnect after restart, reconcile the phone's earlier approval and produce one resolution notice. This depends on the supported offline permission and cache-retention choices in [Decision 50](../define-rust-gateway-product/decisions.md#50-support-offline-work-on-capable-devices) and paired-device verification.
