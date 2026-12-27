## Why
A launcher update replaced the Rust selection and passed its version check with an older executable. Local builds can share a public version. A second deployment may never run after the first restart interrupts the chat.

## What Changes
Make each local activation independently verify the running launcher, Rust selection and active backend. Reject mismatches and roll back within the existing systemd handoff.
