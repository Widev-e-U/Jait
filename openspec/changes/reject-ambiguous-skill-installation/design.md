## Context

The shared JSON reader supports a route-specific object check. Skill listing and toggles share the same authorization helper. Only the installation route needs this check.

## Decisions

Pass an optional check to the existing parser after authentication. Check only decoded top-level installId names. Nested metadata cannot select a package. Exercise both an ordinary duplicate and an escaped duplicate with a null first value.

## Test boundaries

Use the original command behavior with a fixed script in an isolated read-only mount. A successful simulated installation adds a link in the private search directory to the verified read-only demo command. The demo command starts outside the search path and is never executed from writable storage. Keep ordinary local tests self-contained. No real npm process or packages are needed.
