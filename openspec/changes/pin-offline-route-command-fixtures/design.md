## Context

The matrix already supports per-case, read-only command files. The index case needs an extractor with a graph payload distinct from the version-only boot probe.

## Decisions

Extract the three original scripts without rewriting their behavior. Use separate filenames for the graph extractor, fake SSH and maintenance Bun commands. Bind only the selected file. Compare each offline path with its expected manifest path and the bytes compiled into the test before passing the command to the gateway. Leave the writable fixture home separate and never clean up a mounted command path. Keep the existing permission modes for ordinary test runs.

## Risks

The maintenance test depends on working-directory markers and sanitized environment variables. Exercise success, a test failure and all three environment checks. Compare graph output with the original payload. Keep SSH fully simulated in a container without networking.
