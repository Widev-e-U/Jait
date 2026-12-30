## 1. Specify

- [x] 1.1 Compare native session search, trace recovery, executing scopes and target ownership.
- [x] 1.2 Validate this change strictly before editing runtime code.

## 2. Implement

- [x] 2.1 Bind registry history reads to the authenticated session and live local or paired authority.
- [x] 2.2 Check the caller and retrieve the requested evidence in one read transaction.
- [x] 2.3 Add allowed and denied registry scenarios while retaining the ranking and trace controls.

## 3. Verify

- [x] 3.1 Run mounted and contract tests and inspect all local, delegated and paired call sites.
- [x] 3.2 Record results and remaining requirements in the compliance map.

## 4. Paired path binding

- [x] 4.1 Inspect paired scope resolution and distinguish chat paths from workspace roots.
- [x] 4.2 Strictly validate the added scenario before changing paired admission.
- [x] 4.3 Bind the original paired chat path and check a sibling move and fresh admission.
- [x] 4.4 Verify paired execution and record remaining limits.
