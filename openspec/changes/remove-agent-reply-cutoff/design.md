## Approach

Use the existing incremental stream journal for delivery. Track successful writes in both sink paths for recovery. A dropped or failed write must never appear in the acknowledged response. An abandoned attempt still rolls back before retry.

Separate provider input sizing from durable output. Preserve complete assistant text, dividing large responses at UTF-8 boundaries into existing assistant records in one transaction. Carry tool calls only on the last record. Rebuild a single transcript from the ordered records. Keep only the text that fits the next request in the working context and reserve room for complete tool metadata and results.

## Risks and verification

Exercise escaped text, multibyte boundaries, failed writes, retries, tool correlation, storage rollback and replay. Preserve per-frame and per-record checks and all admission and authority checks. Use an isolated deployment snapshot based on the verified running gateway.
