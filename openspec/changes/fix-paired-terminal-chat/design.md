## Decisions

Keep the complete model ID for selection, search, persistence and transmission. Prefer catalog names and decode the model segment for saved Jait IDs. Treat decoded text as untrusted terminal output.

Use the existing terminal routes for account sign-ins with a saved pairing. Require both the signed-in account and its active device credential, checked on each scoped request. Keep browser-approved credentials on their existing path. Only use the project root after local trust and clear it when chat closes. Gateways without support retain the existing sign-in flow. Never retry a rejected message on another route.

After device registration the account-signed-in CLI sends a bearer-only HEAD to the terminal settings endpoint. A 401 challenge identifying Jait-Paired-Node opts in. Only then does the client include X-Jait-Node-Credential on scoped calls to the same gateway with redirects disabled. The middleware verifies the bearer without cookie fallback, matches a live device to its current owner and removes the proof header before dispatch.

Preserve origin, device, session, project, provider, supervised mode and tool checks. Keep secrets out of logs, model inputs, UI and additional persisted state.
