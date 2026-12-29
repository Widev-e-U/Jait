# Plan Run worker pause verification

Strict OpenSpec validation passed before implementation in execution `19dd803b-d59e-4a96-989a-00ad31dad9ed` on terminal `term-01a2bde4-aef1-74cf-b048-7277132c1296`.

Before this change, the native worker could detect a profile pause while the profile remained paused. Both dispatch and settlement consult the same frozen profile comparison. The earlier profile save did not withdraw an attempt's persisted claim. Restoring the original profile before the next check could therefore leave its earlier attempt eligible to settle. The HTTP profile route and mounted profile tool also lacked a wake on the Plan Run worker. Its idle loop waits for an explicit notification, current attempt settlement or a scheduled retry after capacity or database errors.

The new slice uses the existing task's frozen worker and attempt identity for the pause. The profile and attempt changes share a writer transaction. The post-commit worker notification can address exact active attempts and reuse the owner-only run event, whose payload carries run and plan identifiers. The worker's current-attempt guard remains authoritative if the local task has not registered its cancellation token yet.

Both gateway profile handlers now share one save operation. It selects only the owner's current attempt for the exact saved agent in the native run definition. Profile changes, attempt history and aggregate run state share the database transaction. A successful commit cancels the exact registered execution and publishes one refresh per affected run through the owner event sink. An active execution keeps its existing resource reservation until it exits. Restoring a saved worker wakes admission without resetting interrupted attempts.

Post-edit strict validation and whitespace checks passed in execution `566057a3-3b48-4407-8784-f715475ae2c6`. The combined Rust batch is execution `07862cc8-2e73-4832-9530-c23ffbc75d96` on terminal `term-01a2bdee-68c9-776b-aae3-c1effa876092`.

The first test execution ended during compilation without a test result. The retained log shows 319 seconds in the shared build queue before compilation began. The combined verification includes the same four filters and the checkpoint scenarios in execution `e9d5b30e-1dbe-462b-87e7-d286513d9d39` on terminal `term-01a2bdf6-d4af-79d9-9610-bab60dfcf07e`.

Both profile-specific regressions passed in the combined execution. The authenticated HTTP and mounted tool fixtures denied a foreign profile, retained the foreign run, and rolled back the profile and attempt together on an injected write error. They also checked cancellation after commit, preserved attempt history and worktree reference, rejected late settlement after restore, kept dependents waiting and dispatched independent work. The restore scenario woke the idle scheduler and dispatched the previously blocked worker. All four Plan Run and related filters passed within the batch. The batch exit reflects a separate checkpoint replay fixture failure.

All 49 Rust scenarios passed in execution `2b945d63-a51d-4240-80b3-9d84184a8f2e` on terminal `term-01a2be03-3333-7ff6-ab26-b5bc0c76ffd3`. The retained log records zero failures. The terminal closed with no captured process exit code, so the next combined run will also record a clean tracked exit.
