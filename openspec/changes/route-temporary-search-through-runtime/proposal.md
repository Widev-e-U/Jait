## Why
The temporary chat route names a private runtime module and prevents Rust binary verification.
## What Changes
Expose only the existing read-only search helper through the runtime inside this crate.
## Impact
The temporary route keeps the same inputs, checks and output. No public API changes.
The temporary chat binary fixture also needs SQLite-compatible count types to verify storage after reads.
