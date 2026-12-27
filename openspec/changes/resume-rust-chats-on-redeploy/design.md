## Decision

Keep the existing durable turn and use its recovery row on both graceful shutdown and abrupt death. The shutdown signal marks each active, uncancelled chat before cancelling it. Failed work interrupted by shutdown leaves its record open, even when cancellation is surfaced as a provider or tool error. Normal completion and prior explicit cancellation still persist terminal events.

An independent shutdown journal would add another write and a second source of turn state. Treating every provider error during shutdown as recoverable would also risk reviving chats that users had already stopped.

Startup uses the existing owner-bound recovery claims and normal admission. Four recovery preparations can run in parallel, compared with two in TypeScript. Queue reads use the read pool and an indexed cursor. Neither path waits for a resumed stream to finish before admitting the next chat.

## Validation

Use a gated model fixture to show four recovered chats reaching the provider while every response remains pending. Exercise process-level recovery after SIGTERM and forced termination, and verify that explicitly cancelled chats stay stopped. The admission fixture measures gateway dispatch under a controlled provider workload. Real-world latency also depends on the provider, database and deployment environment.
