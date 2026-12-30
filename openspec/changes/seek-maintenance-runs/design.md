## Context

The route passes an optional job ID into the service. The service currently binds it inside an OR expression that SQLite cannot use to seek by job ID.

## Decisions

Choose between two static queries after discarding an empty job ID. Bind the filter and limit as parameters. Share the columns and ordering, including the ID tie-break, across both queries. Keep the existing per-row authority check.

## Verification

Compare filtered and unfiltered results on a local SQLite fixture and check the sparse-job query plan. Run the existing authenticated binary case and the offline TypeScript route contract.
