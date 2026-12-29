## Approach

Use the local system Python 3.12 interpreter with an explicit standard library subset and its resolved shared libraries. Validate ownership, file modes and paths before copying into a fresh private retention directory. Check copied files by digest and mount only those copies read-only in the exact cases. Bind the existing script at its frozen manifest path. Record runtime digests and reject drift before accepting evidence.

Use the owner checkout disposable path as a short container-only tmpfs for managed preview, matching run.mjs. Keep network disabled, all capabilities dropped and writable volumes non-executable. Never expose the engine socket or a host library directory.

## Alternatives and limits

A second image would need a separate offline trust decision. Rewriting the simulators could lose protocol checks. Fail the affected cases on unsupported runtimes. Other tests have no Python prerequisite.
