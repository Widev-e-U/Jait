## Why

The repository, strategy, plan, todo and proposal read mappings omit dedicated binary privacy tests. A passing lifecycle test alone would not reveal that a response lost its cache policy or that HEAD began writing data.

## What Changes

Retain every original test. Add the three existing privacy tests to the six GET mappings they exercise. Compare the retired handlers offline, run the original and additional tests together and require matching source fingerprints before recording an advantage.

## Impact

Only migration evidence changes. No runtime, approval, transport, scoring, private-event or ledger rules change.
