## Context

The base image supplies Node and shell utilities. It lacks Git. Enabling executables on writable temporary storage would let fixtures run unreviewed scripts.

## Decisions

Maintain a literal set of nine reviewed cases alongside the original two. Use their union for both copy selection and binding. Keep Git outside the shared binary directory, preserve its digest checks, and reject lookalike names. Verify the copied program with local commits and worktrees inside private temporary storage. Keep every writable mount non-executable and the network disconnected.

## Risks

Names can drift or a new fixture can start needing a wrapper. Check the names against the inventory and inspect dependencies before extending the list. Do not mount Git for cases that require executable wrappers to redirect remote operations.
