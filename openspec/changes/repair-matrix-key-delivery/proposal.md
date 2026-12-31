## Why
Bridges cannot read custom key envelopes and cached events stay locked.

## What Changes
Use Matrix key distribution and request formats and refresh obsolete delivery markers.

## Impact
Rust Messenger sync and encrypted sends.
