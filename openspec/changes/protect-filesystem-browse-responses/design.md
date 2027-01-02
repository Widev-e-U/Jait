## Context

The three GET routes share one handler. Authentication, remote dispatch and local work all have early exits. HEAD uses the GET route and the framework removes its body.

## Decisions

Use one response layer for the filesystem and project file routers. Apply the default Cache-Control value after dispatch only on GET and HEAD. Preserve the existing download header and leave writes untouched. Leave stronger explicit policies alone. Keep the existing directory checks, bounded blocking lane, owner filtering and remote authorization. Never fall back to local directories when a remote node is missing.

## Verification

Run the reference handlers with a disposable directory and an in-memory node adapter in a networkless container. Check the Rust binary with isolated accounts, synthetic paths and an unavailable node. Use separate evidence for each route. Do not infer access control differences from the reference adapter.
