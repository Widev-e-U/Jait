## Context
The route checks the active session owner and queries by both session and sub-agent ID.
## Decisions
Use private_history_response on the successful branch. Exercise the header over HTTP with persisted content and retain the denial cases.
## Risks
A body regression would break expanded chat cards. Keep the existing field assertions and compare the TypeScript handler offline.
