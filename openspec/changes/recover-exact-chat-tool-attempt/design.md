## Context

The chat history importer saves the source chat, message and call identifiers when it omits an older tool result. The conversation trace service currently reads a limited recent message window. The mounted conversation tool derives the real owner from its execution context and can restrict an agent to its current chat.

## Decisions

1. Accept a paired message and call selector on `chat.traces`. Use the existing owner and session restriction and look up only the selected message within its chat. Resolve exactly one persisted call with that identity. Treat a missing, ambiguous or malformed reference as unavailable and keep normal history requests on their existing path.
2. Return only the selected call, with the original retained status and its available details. Use the existing tool result boundary for large or unavailable evidence. The lookup never dispatches a tool or creates a new attempt.
3. Put both selectors inside the args of recovered history references so they can be passed intact. Keep the existing top-level reference fields readable for saved references.

## Verification

Use a mounted conversation trace fixture with an older message outside the normal window and two separately recorded attempts. Verify exact lookup, unchanged ordinary history, denied cross-owner and cross-chat access, and a missing call. Inspect generated importer references and the dispatch path for unexpected effects.
