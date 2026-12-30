## Profile boundary

The web [template](../../../apps/web/src/lib/agent-templates.ts) supplies editable text and sets the existing profile pause flag on the lifetime-agent draft. The [creation flow](../../../apps/web/src/components/manager/agents-page.tsx) submits that draft to the authenticated profile route. The Rust [profile store](../../../packages/gateway-rust/src/services/persona_profiles.rs) uses the authenticated owner, validates reporting relationships, reconciles existing schedule links and commits the profile. The saved agent uses the account's existing settings and the authorization for each task.

## Startup self-check boundary

The [startup sweep](../../../packages/gateway-rust/src/runtime/application.rs) invokes the saved-agent self-check service. Before making a model decision, the [service](../../../packages/gateway-rust/src/services/persona_self_check.rs) reads the current owned profile and skips work while scheduled tasks are paused. Use that durable pause for the lifetime-agent template. The owner can explicitly enable scheduled tasks through the existing Profile control. Regular drafts and the other templates keep their existing draft defaults.

## Verification

Use the repository's offline Rust binary suite and isolated fixture database. Save a draft with edited text and the lifetime template's scheduled-work pause. After startup, observe the profile's skipped check with the pause reason. Check anonymous access, denial of an update to the owner's profile by a second account, and the second account's empty profile list. Compare the stored owner, job, Thread and approval state around the save and after a restart on the same fixture database. Reload the profile as the owner and compare the saved text and configuration. Use the existing profile and settings checks for the shared service and effective authority.
