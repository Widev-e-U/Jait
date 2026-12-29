## 1. Specify

- [x] 1.1 Trace native coordinator and provider projections, source-backed prompt boundaries and retry authority.

## 2. Implement

- [x] 2.1 Carry the authorized native prompt boundary through request budgeting and provider size retries.
- [x] 2.2 Enforce the retained prompt pair and use the existing capacity error when it cannot fit.

## 3. Verify

- [x] 3.1 Inspect the initial and retried model requests for the exact prior prompt and current instruction.
- [x] 3.2 Check insufficient room, absent prior prompt, authorization and provider-owned history compatibility.
