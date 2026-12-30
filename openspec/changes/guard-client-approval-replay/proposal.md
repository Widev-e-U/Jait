## Why

Stored browser-format approvals bypass the provider approval checks. An incomplete request can advance both replay cursors.

## What Changes

Check required browser approval fields before publishing stored events or trajectory rows.

## Impact

Keep valid client call IDs, explicit null arguments, access controls and provider conversion intact. Leave public manual writes disabled.
