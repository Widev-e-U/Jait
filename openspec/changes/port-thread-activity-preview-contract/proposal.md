## Why

The shared thread activity type carries an optional `detailsDeferred` field that tells clients when they can request fuller activity details. The Rust wire type currently drops this field when it deserializes and returns an activity.

## What Changes

Preserve the optional boolean in the Rust thread activity wire type. Maintain the distinction between an omitted field and an explicit `false`.

## Impact

This change updates the typed wire representation. The existing thread activity routes already emit the marker, and their handling of activity records is outside the scope of this change.
