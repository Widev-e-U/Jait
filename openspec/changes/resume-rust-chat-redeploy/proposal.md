## Why
Repeated deploys exhaust productive Rust chats. Background command follow-ups also lose restart eligibility.
## What Changes
Resume eligible chats with an internal prompt and renew retries after sustained progress.
## Impact
Rust chat admission and startup reconciliation use existing session records.
