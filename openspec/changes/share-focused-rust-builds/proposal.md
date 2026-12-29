## Why
A filtered library test holds the gateway build queue while its tests run. Other filters wait even when they need exactly the same executable.

## What Changes
- Try running focused Linux gateway library filters from private copies after compilation.
- Keep Cargo responsible for checking freshness for every request.

## Impact
Local development runner and focused batches only. Full verification and deployment stay unchanged.
