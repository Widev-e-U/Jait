## Why

The worker pin regression covers persona restrictions. The automatic skill
selection path needs an explicit regression for the same restriction.

## What Changes

Verify the Rust worker's skill selection against a stored persona allow-list
with empty pins, explicit pins, and automatic selection.

## Impact

Rust worker selection tests and offline TypeScript comparison evidence.

Extend verification to the model request produced by a thread with a saved
agent. Keep the existing selector tests and the public tool boundaries.
