## Scope

Use in-memory timing observations and a fixed ordered checkout plan in an
offline Rust integration test. Compare total median and minimum and per-tool
call counts, operation percentiles and summed time per journey with the saved
TypeScript reference. Match its nearest-rank percentiles and one-decimal
reporting. Validate exact step and tool identities and finite, non-negative
durations for the entire input before collecting any report statistics.

Browser driving, per-step reports and production behavior remain outside
this fixture.
