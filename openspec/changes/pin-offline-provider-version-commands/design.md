## Context

The local update test checks npm arguments, stripped secrets and the installed package before reporting the new version. The periodic service only reads its version and must never receive npm from the install fixture.

## Decisions

Choose an exact command list by suite and test. Verify each file separately and mount it read-only with only its siblings for that case. The test checks the expected path and compiled content. Use ordinary fixture creation for local tests and preserve all route and service assertions.

## Risks

The same command name has different behavior in each case. Keep copies in distinct directories. Clean up only writable test storage. Reject changed bytes or a directory supplied for a different test.
