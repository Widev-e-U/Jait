## 1. Implementation
- [x] 1.1 Schedule deployment once and ensure fairness
- [x] 1.2 Share matching concurrent requests
- [x] 1.3 Expand isolated tests and expose queue status
- [x] 1.4 Verify concurrency and measure contention

## Verification
The local deployment, coordination, isolated test, build queue, compiler guard,
progress and source review suites passed all 85 checks. With two deployments
and an older ordinary job waiting behind a holder, the observed order was
deployment, ordinary job, deployment. Matching overlapping builds and tests
each invoked the fixture once. A subsequent build ran again. These checks
measure scheduling behavior with fixtures. End-to-end deployment time with
the new scheduler has yet to be measured.
