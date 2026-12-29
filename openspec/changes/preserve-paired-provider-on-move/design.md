## Context

A paired account has metadata and no local process. Its local availability check always fails. For moves, the gateway already resolves current filesystem registrations against the signed-in user and active node credentials.

## Decisions

Keep the registry owner filter. Distinguish an invisible registration from a genuinely unregistered name. Let only an active paired account supply its owner and device match for selection. All other adapters keep the original probe. Require a live device advertising the provider type even after an account match. Do not start a provider or pass credentials to the device.

## Verification

Run the offline TypeScript helper with a signed-in owner, a missing capability, mismatched devices and a hidden ID collision. Use an isolated Rust gateway for the move and revocation tests. Check that the local availability probe still fails and disposal blocks selection. Restore no comparison credit without current matched evidence.
