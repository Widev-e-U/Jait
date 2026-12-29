## Context

The status and login tests give the same command names different behavior. The login test also records authentication and logout calls.

## Decisions

Use the existing provider command selector and verify the exact directory and command bytes in Rust. Keep separate command sets for status and login. Write markers under the isolated gateway home. Compare the original responses, allowed arguments and environment checks against the pinned versions offline.

## Risks

Accidental sharing could make an unrelated case pass. Verify exact selection, digest rejection, and no executable writable storage. Preserve every existing route assertion.
