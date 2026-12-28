## Why
A cached owner can differ from the saved owner when an add request replaces a manual.
## What Changes
Model the decision for a plain GET manual offline before wiring a writer. Keep the public tool disabled.
## Impact
Rust unit tests and comparison evidence only. No registration, storage changes or network calls.
