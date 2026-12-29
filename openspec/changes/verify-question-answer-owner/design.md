## Context

The existing local HTTP fixture runs both question route implementations and records their responses, events, waiting results and pending state.

## Decision

Add an isolated submit scenario using an unowned request and a valid answer. Assert the exact reference resolution, then compare the complete native observation against the expected refusal and retained request. Retain the existing composed gateway test for owned, foreign and unowned requests.
