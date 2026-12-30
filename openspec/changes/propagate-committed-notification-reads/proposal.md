## Why

[The Bible](../../JAIT-BIBLE.md#respect-attention-and-make-it-easy-to-respond) and [decision 22](../define-rust-gateway-product/decisions.md#22-make-proactive-communication-interactive-across-devices) require synchronized notification state. A phone or socket can disconnect after the gateway saves a read and before the handler sends the dismissal. A retry sees an already read item and leaves other connected devices showing it.

## What changes

Hand each successful read to the existing owner delivery path from the job that saves it. Keep the current chat access checks, identity matching, HTTP responses, wire messages and mobile registration checks.

## Impact

This covers the Rust WebSocket and mobile read handlers. Dismissing an alert never answers a question or approves work. No new storage, credentials, retry queue or contact channel is required.

Verify client attention using an interactive Chat approval and a Thread question. Both exercise the owner receipt across connected apps and on reconnect.
