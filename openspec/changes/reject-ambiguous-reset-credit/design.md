## Context

The shared body parser can validate a JSON object before a map folds repeated names. Account validation, JavaScript string lengths and trimming must stay unchanged.

## Decisions

Use that parser with a route-specific typed check for idempotencyKey and creditId. Ignore nested and unrelated fields. Reject repeated names even if the first value is null. Check the provider start marker is absent before the first valid call. Verify the valid call still delivers the expected parameters.

## Risks

The batch test also covers staged updates. Keep the existing update test and its command fixtures unchanged and recheck its comparison independently. For offline reset tests bind only the original simulated provider script with a checked path and digest. Keep the separate private account home non-executable and external networking disabled.
