## Behavior

The project response identifies a terminal-capable paired device using the authenticated gateway connection. The web client uses supervised access for a paired project, including a draft or an old chat that stored Full Access. Explicit unsupported API requests still fail at admission.

## Session state

Use the existing session state keys for the provider, per-provider models, reasoning effort and chat mode. Keep the sidebar summary in step with the state in one transaction. Terminal updates reach the owner's active browser through the existing session event channel. The scoped terminal endpoint returns only the supported selection fields and basic session details. A bounded wait can invalidate a snapshot, then the client authenticates a fresh read. The wait carries no credentials or arbitrary browser state in its result.

## Client lifecycle

Seed a new chat with the chosen defaults. Read an existing chat before activation and ignore replies belonging to an older session or pending local edit. Cancel watches on switch or exit and reconnect with backoff. Keep the terminal editor and draft intact on remote changes. Send changes to mode or reasoning effort individually so they preserve a concurrent provider pick. Preserve exact model IDs and clear derived labels and effort choices on change. Never retry a rejected message automatically.

## Compatibility and privacy

No schema migration or new permission is needed. Old clients can ignore extra fields. A new client tolerates a gateway that lacks live selections. A device never joins an account-wide WebSocket or gets access to keys, hidden instructions or other sessions through synchronization.
