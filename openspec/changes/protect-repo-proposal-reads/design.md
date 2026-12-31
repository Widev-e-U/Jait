## Decisions
Use the same read predicate for dispatch and Cache-Control on both result paths. Preserve authentication, body limits and repository ownership checks. Compare with isolated Fastify handlers and test persistence with a real offline gateway.
