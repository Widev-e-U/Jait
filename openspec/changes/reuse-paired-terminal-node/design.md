## Decisions

The node runner checks for a credential belonging to the selected gateway and local node ID. Use that result to decide if device registration is necessary. A terminal chat session still needs its own authentication. For existing account-based pairings the launcher verifies the saved account session or asks for terminal sign-in.

Keep matching browser credentials on the device-scoped chat path. A rejected browser credential can also have a stale copy in the node runner's store, so retain the existing reapproval path after rejection. A transport failure must stop the check without starting a pairing. Neither the device name nor a known node ID proves authorization.
