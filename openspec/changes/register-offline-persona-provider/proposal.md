## Why

The persona chat and team room cases save a profile with provider ID `codex`. An isolated gateway has no account for that built-in provider. The request fails before it exercises the ownership checks.

## What Changes

Give just these two binary fixtures an explicitly registered, inert provider with the expected ID. Check that the same ID is refused on a fresh gateway without that registration. Confirm that a refused request creates no profile.

## Impact

Only disposable binary fixtures change. No provider is connected, no account is read and no production setting or validation changes.
