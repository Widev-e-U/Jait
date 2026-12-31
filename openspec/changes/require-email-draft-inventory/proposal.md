## Why
The web client posts draft actions to Rust. The exact client operation list omits that route, so the inventory gate fails.
## What Changes
Require the draft operation and its ownership fixture alongside all existing entries.
## Impact
Only Rust inventory verification changes. No email is sent and no runtime behavior changes.
