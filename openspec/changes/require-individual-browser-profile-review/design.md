## Shared tool admission

Use the profile mutation classification from the existing [browser profile tool](../../../packages/gateway-rust/src/routes/browser_profiles.rs). The [consent executor](../../../packages/gateway-rust/src/security/consent_executor.rs) already provides an owner-bound pending review and accepts a decision for that exact action. Browser-profile mutations continue through this individual review in personal Chat, including Full Access. This keeps the approval reason, action preview and one-use consent bound to the profile change.

Inventory calls stay read-only and use their existing authority checks. The browser setup control belongs to the authenticated Settings surface. Keep rejecting unknown and private setup actions at the tool boundary.

## Verification

Run the existing authenticated offline regression against the shared executor. It checks read access, invalid actions, rejection, approval and owner-scoped browser data. Exercise the consent classification in a Full Access fixture and inspect the shared path that applies the individual review.
