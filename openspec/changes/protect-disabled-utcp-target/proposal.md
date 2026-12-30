## Why
Replacing a disabled manual can silently reactivate it.
## What Changes
Refuse disabled or malformed target states during private staging and locked validation.
## Impact
Only Rust staging changes. Public manual writes stay disabled.
