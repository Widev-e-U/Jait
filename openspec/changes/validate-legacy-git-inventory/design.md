## Context

The fallback for older paired devices reads the verbose branch list with color disabled. Dropping two bytes without checking them lets a malformed response manufacture a branch name.

## Decisions

Accept the normal, checked-out and linked-worktree markers. Require the name immediately after the marker. Use the existing ECMAScript whitespace helper for the name and commit ID boundaries, then validate the lowercase hexadecimal token and length. Preserve the order, worktree paths and independent local and remote flags.

## Risks

Extra leading whitespace before a name must remain invalid. Multiple separators after the name occur in real aligned output and must remain valid. The comparison is limited to the legacy fallback. The modern inventory protocol and all remote execution boundaries remain unchanged.
