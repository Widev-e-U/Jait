## Why

The offline reference replaced an explicit private-network grant and malformed settings with false after one-time approval. A plain add does not request a policy change.

## What Changes

Refuse plain replacements of manuals whose saved allowPrivateNetwork is present and differs from boolean false.

## Impact

Only staging changes. Preserve existing consent, identity, network and path checks. Keep manual writes disabled.
