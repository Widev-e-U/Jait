## Why

The machine client lists and saves enrollments at the same path. The current inventory chooses the first matching Rust method and omits the write contract. A path match can therefore hide an untested owner operation.

## What Changes

Track listing, enrollment and machine actions by their exact methods. Check the client with an offline request recorder and exercise owner isolation and stale versions through the isolated Rust binary.

## Impact

Only gateway verification changes. Retain all original interface rows, exclusion tests, contracts and frozen comparisons. Neither machine enrollment in the managed gateway nor a connection to a machine is needed.
