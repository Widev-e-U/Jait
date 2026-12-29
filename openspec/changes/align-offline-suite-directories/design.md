## Context

The runner builds container arguments from a validated suite identifier. Some tests use shorter directory names. Two other suites use names nested within their private test directory, so those names require no mounts.

## Decisions

Replace the derived directory for the eight exceptions with the literal directory each fixture already uses. Keep the existing private temporary mounts, limits, and read-only bindings. Never derive new writable paths by scanning source at runtime. Reject a change in the regression if it adds a writable mount or grants a different suite access to the exception.

## Risks

A later rename could invalidate a fixture. Compare the chosen literal with the owning Rust source during verification and run the actual cases in the isolated runner.
