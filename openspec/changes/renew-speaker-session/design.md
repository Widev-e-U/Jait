## Approach

The ESPHome bridge in jait-home-assistant owns the session file. Run one
maintenance loop alongside the box loop. Serialize file checks and renewal
with reconnects. In the last two days of the session use Jait's existing
refresh endpoint on the local gateway. On an empty or rejected refresh,
check the existing session against the account endpoint before deciding it
cannot be used. Limit retries and reset the delay on credential changes.

Verify each new session against the same account and a later expiry. Replace
the private file atomically only if it still contains the original session.
Allow an active voice turn to finish before rotating the socket. Keep the
reasoning fallback and voice socket on the same account.

## Boundaries

Keep the gateway's normal expiry and sign-in policy. A stale access token
alone cannot authorize a new session. A verified replacement must work
without restarting the service. Remote URL overrides, explicit tokens and
direct Realtime connections keep their existing behavior. Do not copy
credentials to reports, logs or command arguments.

## Recovery after an extended outage

The existing refresh route has no independent proof of account ownership
after a seven-day login expires. Keep that route unchanged. Use the existing
individually reviewed settings action to establish fresh authority. The
request accepts only `speakerSession: "renew"` in an interactive personal
chat owned by the gateway owner. It accepts no address, path, token or account
identifier. The approval explains that this grants a normal seven-day account
session to the existing speaker.

Use the configured gateway state directory on Linux. Only operate on its
existing `secrets/jait-voice-token.txt`. Check the old record's signature,
account binding and expiry solely to establish which file can be replaced.
The old record cannot authorize a request. Require a live account owner and
a single-use approval for the same file and session. Recheck immediately
before replacing the private file using directory-anchored writes. Never
return either credential or the private fingerprint. This is limited to the
Linux Rust gateway that provides these write and approval guarantees.

Gateway deployment is separate. Restarting the bridge loads the maintenance
fix without restarting the shared gateway.

## Discovery

Add speaker renewal examples to the existing account capability. Keep tool
availability dynamic. Only the Linux Rust implementation advertises the
speaker renewal field in its settings schema. Clients should check that
schema before requesting the operation.
