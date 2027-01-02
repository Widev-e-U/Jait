## Why

One-time consent should show the manual address the owner actually supplied. A URL parser may discard a tab, translate a backslash into a path separator or encode an unescaped space. Invisible format controls can also change the way a person reads the preview.

## What Changes

Reject those characters in a proposed manual address before creating a request. Keep standard percent encoding intact and retain the current owner, path and network checks.

## Impact

Only private staging and its regression tests change. Public manual writes stay disabled. Existing saved manuals and their discovery policy are outside this change.
