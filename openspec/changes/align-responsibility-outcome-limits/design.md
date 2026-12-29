## Counting text

The [reference service](../../../packages/gateway/src/services/agent-work.ts) validates a trimmed result and peer questions and an untrimmed note. Its installed validator counts Unicode code points. For valid Rust strings each char is one Unicode scalar value. Preserve trimming and count those values for schema limits only. The separate activity preview slices by UTF-16 units and keeps its current behavior. No input normalization or truncation is needed.

## Failure boundaries

Preserve rejection of embedded nulls, invalid or empty required text, unknown fields and unauthorized recipients. Keep claim validation inside the transaction. A later invalid question must roll back earlier peer inserts. Compare decisions, stored state and children against the existing reference runner and exercise actual lengths at and beyond each boundary, including combining marks. Keep the existing 27 examples.
