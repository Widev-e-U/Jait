## Why

The assessment history endpoint accepts GET and HEAD through the same router. Its handler only recognizes GET before processing requests to start work. A request for headers belongs to the history reader. History and individual results also contain private operator data.

## What Changes

Route both read methods to the authenticated history reader. Require POST for starting work. Set the private, no-store response policy on history and detail reads, including denials.

## Impact

Keep the existing authentication, operator ownership, scope validation, cancellation behavior and action responses. No scope or assessment is needed to verify the read path.
