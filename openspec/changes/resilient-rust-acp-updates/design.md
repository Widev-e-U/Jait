Batch ordinary provider updates that are already available, using bounded groups and preserving the immediate first update. Use the existing transaction writer. Acquire the SQLite write lock at transaction entry for ACP stream commits so the existing busy timeout can absorb temporary writer contention. Complete writes in stream order, including across approval, steering, and terminal boundaries. If a batch crosses the existing reply limit, commit the prefix that fits before reporting the limit.

Keep provider updates and protocol control traffic in bounded queues. An update waiting for an available position keeps its original order, and the turn owner continues to service control requests. The transport reader continues decoding replies and callbacks. An exhausted budget or a closed consumer has a distinct error. Preserve committed events, respect existing prompt retry fences, and settle the affected turn.

Persist ACP chat events before publishing them. Allow a bounded live backlog for slower readers. When that backlog fills, let the client replay from persisted history while the turn keeps writing. Keep the existing event payloads, sequence, and access checks.

Compare both gateways on identical local fake ACP inputs. Record successful turns, ordered event counts, time to first token, and duration. Report results for the measured workloads.
