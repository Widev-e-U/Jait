## Context

The registry returns a one-use function. The route calls it after asynchronous discovery and database reads. Identity is currently checked before those reads finish.

## Decisions

Retain the probed adapters with their rows until the function runs. Resolve each ID for the caller at that point and require the exact same adapter. Preserve row order. Do not retry a probe or hold a registry lock across an await.

## Risks

Adapters live until the listing is consumed or dropped. A changed row can be absent until the next request. This check covers registry replacement up to consumption and does not guarantee a transaction across response delivery.
