## Why

Repeated installId fields can cause an authenticated request to select a different package than the caller expects. A package installation needs a single unambiguous selection.

## What Changes

Check decoded top-level installId fields before resolving or launching the installer. Preserve selection of the default when the field is omitted. Exercise the real gateway with a simulated installer and compare it with the offline reference route.

## Impact

Only ambiguous skill installation requests change. Retain all authentication, package validation, argument separation, environment checks, cache invalidation and error handling. Keep installation offline.
