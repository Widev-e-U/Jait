## Context
The TypeScript handler checks cached ownership before reloading the document.
## Decisions
Derive the proposed row from an interactive owner's identity and a limited input. Bind one explicit decision to fresh request and action IDs, session and exact preview. Read the scoped document before and after the callback. Require a unique unchanged target or continued absence. Ignore unrelated edits.
## Risks
A later writer must authenticate the caller and decision, enforce expiry and cancellation, and repeat validation inside a serialized commit. A staged row grants no authority.
