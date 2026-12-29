## Why

The update check currently writes a simulated npm executable to the same private directory as its data. The offline runner blocks execution there. The existing node update fixture returns a fixed version and cannot exercise this route's version parsing.

## What Changes

Give the exact registry case a distinct read-only command. Keep the published version in private test storage. Preserve the authenticated response and the sign-in check.

## Impact

Only the offline integration test and its runner change. No network access, package installation, deployment, production update or comparison credit.
