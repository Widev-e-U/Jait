## Why

A finished conversation can show a ready composer while its chat row still spins and the project counts it as running. The transcript and the sidebar receive completion over different connections.

## What Changes

Recheck confirmed sidebar activity against the gateway when the open chat becomes idle and when background activity may be stale. Keep immediate feedback for pending sends and the existing status icons.

## Impact

Web chat activity and browser regression coverage. The gateway already provides the necessary ordered snapshot.
