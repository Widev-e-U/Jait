## Conversation lifetime

Use the existing session creation and Chat routes. A request with `contextMode: temporary` creates an owner-bound process-local session without inserting a row into the saved session table. Admit only direct authenticated sends. Reuse the native provider resolver and turn coordinator with an in-memory history and replay store. Recheck the account and the local project binding for each admission and read. Return a capacity error when the live store reaches its limit.

Serve the owner's session, messages, live stream and event replay from the same store. End through the existing archive or delete action. Invalidate the handle, discard state and cancel the admitted turn before returning. A gateway restart leaves the ID without a live backing session. The saved-history, sharing, branching, search and recovery services have no session row from which to reopen a temporary Chat.

The first native implementation admits one turn at a time and responds with the existing busy error while one is active. The live tool registry must be able to enforce the retention policy. It includes bounded reads of permitted memories and uploads, subject to disabled-tool policy. Saved-action, workflow, cross-chat, paired-terminal and CLI transports do not have a live-only storage contract and are refused before dispatch. Ordinary project actions keep their existing review and authority. Standard authentication and security audit handling can record the action without its conversation contents.

## Context selection

Default to relevance-ranked reads of existing memories through the native owner and project predicates. Search must skip even search-time cleanup of expired rows. A session or direct turn can specify `temporaryContext` as `authorized`, `provided` or `languagePreference`. Explicit restrictions in user text also narrow the turn. Combine these restrictions before preparing the model and its tools. The provided-material scope omits earlier live messages, personal instructions and saved memories. The language scope omits earlier live messages and permits only standalone authorized language preferences. Mixed or unclassified memories stay out of that scope. Apply the same effective scope when the owner changes the native model or backend.

The product decision about implied requests for broader context remains open. A turn must never widen its session setting. Structured values let clients request the same limits explicitly, including for wording that the local recognizer does not resolve. Return the local lifetime and memory policy on creation and inspection. Disclose that the selected backend receives model inputs and accounts for its own retention.

## Evidence

Inspect durable storage during a turn, after owner end and after restart. Check all recorded evidence and derived memory readers. Test reconnect, foreign-owner denial and a late result that arrives after the session is ended. Record local handling and configured provider retention separately.
