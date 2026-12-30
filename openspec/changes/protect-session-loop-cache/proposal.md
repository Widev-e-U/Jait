# Protect session goal history
## Why
A cache can retain an owner's goals and prior loop decisions after access ends.
## What Changes
Prevent storage of successful GET loop responses, including empty histories.
## Impact
Only the Rust read response header changes. Control actions and stored data stay unchanged.
