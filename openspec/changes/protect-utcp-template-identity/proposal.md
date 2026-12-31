## Why
A saved manual can have a template name that disagrees with its ID. Discovery rejects that record, yet a replacement could discard the mismatch without showing the saved template to the owner.

## What Changes
Require the saved target to pass the same loader identity check used by discovery at both replacement checks.

## Impact
Only Rust staging changes. Manual writes remain disabled. No public contract or approval scope changes.
