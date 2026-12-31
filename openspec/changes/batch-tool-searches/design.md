## Context
The provider adds discovered tools from `data.matches` after checking the authorized tools for the turn. Clients also use that list to render tool descriptions. The existing single-query interface and result format need to keep working.

## Decisions
- Advertise two forms in the native tool schema. Use `query` with optional `limit` for one search. Use `queries` with optional `limitPerQuery` for a batch. Validate the choice in the handler for clients that only support simple object schemas.
- Accept one to eight nonblank strings. Limit each to 512 characters. Return up to three matches per query by default. Allow limits from one to twenty. Reject requests for more than forty total matches and explain how to reduce the limit or split the batch.
- Filter the candidate set once per call. Rank each distinct query independently with the existing search path and retain input order, including repeated queries and empty groups. Put `results` first so the query map survives the start of a clipped preview. Each entry contains `query` and ordered `names`. Put each tool definition in `matches` once, in first occurrence order. The first occurrence supplies the score and matched terms. Scope checks on activation and invocation stay unchanged.
- Respect the existing native chat result budget. For oversized batches, omit parameter schemas from the transcript and state that omission. The turn already loads trusted definitions by name. Check the smaller response against the same budget before emitting or persisting it. Suggest fewer queries per call or a lower limit if it still exceeds the budget. Direct calls and MCP keep full definitions.
- Prefer one batched discovery call when several searches are known. Reuse tools that are already available. Preserve instructions to use the catalog first and to check permission before taking action.
- Show a compact count in the chat row. Keep the existing unique tool list and make the query associations and misses visible when expanded.

## Risks
Large tool schemas can still fill a model context. Keep the existing result budget, limit new work and avoid repeating schemas. Leave the historical single-query reference intact. Check native metadata on the actual registered and advertised paths.
