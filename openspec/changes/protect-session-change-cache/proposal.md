# Protect recorded session changes
## Why
A cache can retain an owner's recorded settings changes after access ends.
## What Changes
Prevent storage of successful reads of individual session change records.
## Impact
The Rust response header changes. Stored records and authorization stay unchanged.
