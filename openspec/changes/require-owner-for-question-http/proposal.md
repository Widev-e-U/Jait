## Why

Decisions 22 and 38 require a question or decision to remain bound to its intended user across surfaces. The Rust WebSocket pending-question snapshot requires an explicit matching owner. The HTTP pending-question route uses a shared input registry that can list and resolve entries without a recorded owner.

## What Changes

- Require a matching, nonempty question owner in the authenticated HTTP list, submit and cancel paths.
- Preserve the existing HTTP result for owned pending questions and late responses.
- Keep ownerless entries available to their existing in-process lifecycle handlers.
