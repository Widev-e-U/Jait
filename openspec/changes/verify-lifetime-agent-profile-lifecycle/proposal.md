## Why

[Decision 51](../define-rust-gateway-product/decisions.md#51-offer-a-customizable-lifetime-agent-as-a-reusable-template) lets the owner save an editable lifetime-agent profile through the normal agent creation flow. The gateway currently considers every unpaused profile for a startup self-check. A lifetime template draft with the ordinary default can therefore reach a model decision after restart without the owner enabling scheduled work.

## What changes

Save new lifetime-template drafts with the existing scheduled-work pause enabled. Tell the owner how to enable scheduled work from the saved profile. Verify the edited profile, the existing owner and work boundaries, and the pause at Rust gateway startup.

## Impact

The scenarios cover saving and reloading the local profile. The offline-watch resolution scenario requires the offline permission and retention choices in [Decision 50](../define-rust-gateway-product/decisions.md#50-support-offline-work-on-capable-devices) and verification with paired clients.
