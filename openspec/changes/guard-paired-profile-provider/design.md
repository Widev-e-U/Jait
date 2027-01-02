## Decisions
Apply the existing registry lookup that distinguishes hidden accounts from absent ones after obtaining the requesting user's active device registrations. Use the same rule for all three callers of the fallback. Preserve local visibility checks. Selecting a provider grants no authority to launch it.

## Verification
Replay the reference handlers with synthetic users, provider registrations and a fake device. Exercise a fresh offline binary through real user registration, pairing and account routes. Verify that private IDs cannot be persisted by a different user, normal device capabilities remain available to their owner and revoked credentials stop qualifying. Do not edit the existing fixtures or register an unconfigured global provider to satisfy them.
