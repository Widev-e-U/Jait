## Why

Plain staging uses the ID as the proposed display name. A replacement could silently discard a distinct label saved by the owner.

## What Changes

Reject an ambiguous name before requesting consent and during locked validation. Keep writes disabled.

## Impact

Only the internal Rust UTCP add candidate changes. Listing and unrelated manuals keep their existing behavior.
