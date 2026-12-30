## Why

The gateway stages project skill revisions from Chat and scheduled reviews. It checks project authority and the active file before publication. Decision 36 now calls for a passing test run by Jait on the exact candidate before owner-approved publication. A review of the work that prompted the change establishes the reason for the proposal. Testing the candidate establishes how it responds to the project’s cases.

## What Changes

- Let the project owner run project-defined behavior cases against the staged skill through the authenticated proposal review API.
- Bind the result to the proposal, candidate bytes and project test cases. Show the outcome in proposal detail.
- Require a current passing result before publishing a Jait proposal. Keep explicit owner approval, stale-base checks and the recoverable previous version.

## Impact

This change updates Rust project skill proposal creation, testing, owner review and persistence. It covers proposals from Chat and scheduled skill reviews under [Decision 36](../define-rust-gateway-product/decisions.md#36-govern-autonomous-improvements).
