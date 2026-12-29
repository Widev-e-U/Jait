## Decisions

The shared provider store listens to the existing gateway node events while it has subscribers. Events invalidate the device list. Only the authenticated provider response supplies device choices and provider types, since the general node registry can include devices outside the account.

A node change bypasses the warm client cache. When a request is running, remember the need for another read. A newer request started after the notification can satisfy that need. Otherwise run one live read when the active request settles, including after a failure. Changes during that read can trigger a further read. Keep the last confirmed choices visible until the new response arrives. Publishing an outdated empty list would reset a valid remote selection to Gateway.

Keep ordinary subscribers on the shared request and leave explicit gateway probes and their throttling intact. Stop listening after the last subscriber leaves. The automation hook continues to maintain its repository and node state.
