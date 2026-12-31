## 1. Tool definitions and adapters

- [x] 1.1 Consolidate ordered mappings in tools/contracts.rs and tools/tool_names.rs and compare every entry.
- [x] 1.2 Share validation, result and cancellation handling in tools and test conflicting flags, errors and host calls.
- [x] 1.3 Reuse browser checks without changing input order or secret handling.
- [x] 1.4 Verify malformed browser permissions and alias denials never dispatch and valid approvals still work.

## 2. Git requests and local plans

- [x] 2.1 Share the authorized request between routes/git_execution.rs and routes/git.rs and test rejection and success.
- [x] 2.2 Share admission and checkout checks in runtime/plan_integration.rs and review.rs, then verify permit lifetime, cancellation and boundary errors.

## 3. Delivery and recovery

- [x] 3.1 Share team assignment checks and preserve admission, review and recovery boundaries.
- [x] 3.2 Verify stale follow-ups and ordinary restart recovery with local database tests.
- [x] 3.3 Share final result handling and check blocked, cancelled and repeated outcomes.
- [x] 3.4 Share thread stop handling and verify scoped cleanup, room notices, interruption and natural completion.

## 4. Request handling

- [x] 4.1 Consolidate repeated authentication and bounded parsing without changing rejection order.
- [x] 4.2 Check protected routes against valid, unauthenticated, forbidden-origin and malformed requests. Exercise chat requests through the router.
- [x] 4.3 Share WebSocket admission responses and test authenticated, paired, anonymous, invalid and interrupted connections with independent fixtures.
- [x] 4.4 Consolidate WebSocket login state and check delayed credentials and control authorization across a replaced login or socket.

## 5. Chat persistence

- [x] 5.1 Share stream validation, file tracking, activity mapping and statistics while retaining transaction boundaries.
- [x] 5.2 Verify file decisions, rollback, replay statistics and ordered delivery for single and batch writes.
- [x] 5.3 Share live stream delivery across both callbacks and test filtering, limits, timeout detection, notifications and failed writes.
- [x] 5.4 Consolidate ordinary message projection and history reads. Verify rebuilds, redaction, access checks and prompt positions after hidden receipts. Check live updates on size-limited pages.

## 6. Tests and verification
- [x] 6.1 Consolidate repeated setup in gateway unit tests, including the Linux application and socket fixtures, without losing cases or assertions.
- [x] 6.2 Run focused Rust tests, compile checks, formatting, inventory and strict OpenSpec validation.
- [x] 6.3 Review changes and record the measured reduction and verification limits.
- [x] 6.4 Support both verified Cargo executable layouts and check rejection of unrelated output. Run the isolated library fixture.
- [x] 6.5 Share local application consent fixtures and check discovered file listing, pending actions and private execution sessions.
- [x] 6.6 Verify offline device cleanup with migrated tables and the native send order in Messenger sync.
- [x] 6.7 Verify paired startup with an idle thread and interrupted threads inside and outside an owned repository.
- [x] 6.8 Pin embedded shell scripts to independent expected bytes and run the asset tests.
- [x] 6.9 Share owner and browser selection and test session and login boundaries.
- [x] 6.10 Remove duplicate plan route checks and verify validation order, options and integration responses.
- [x] 6.11 Reuse isolated binary startup across five suites and run the plan tests via the contract runner.
- [x] 6.12 Replace duplicate startup and cleanup in standard route fixtures and run each through an isolated gateway.
- [x] 6.13 Reuse consent claim transitions and verify batch boundaries, timeouts, finalization and cancellation.
- [x] 6.14 Reuse provider replay and store authorization fixtures and test both failure modes independently.
- [x] 6.15 Share URL validation across matching routes and check invalid encoding and valid escaped identifiers through the composed application.
- [x] 6.16 Share thread action validation and exercise missing input, denied access, stops, interruptions and turn selection.
- [x] 6.17 Share application shutdown and clients with the original deadlines and verify directory cleanup.
- [x] 6.18 Compare the exact thread action list and payload keys against the existing gateway definitions and run the contract tests.
- [x] 6.19 Check missing thread IDs and missing provider session IDs before sending provider actions.
- [x] 6.20 Remove repeated media error and JSON header handling and verify the response format and empty deletes.
- [x] 6.21 Verify the retired architecture files have no callers, remove them, refresh the inventories and exercise the old route with a protected file.
- [x] 6.22 Share startup for remaining equivalent test fixtures, including reminder and profile restarts. Verify them through the isolated binary.
- [x] 6.23 Verify that route inventories still distinguish binary tests from in-process tests after moving launch code.
- [x] 6.24 Verify that title edits preserve thread selection and authorized provider changes can clear the previous model in SQLite.
- [x] 6.25 Share consent route and store shutdown fixtures. Check ownership, audit, cancellation, shutdown retry and release order.
- [x] 6.26 Check historical review differences against the starting files and run the affected offline cases.

## 7. Failures found during regression testing

- [x] 7.1 Match paired provider names, paths and repository boundaries and check owner separation.
- [x] 7.2 Verify pull request summaries under the normal Git command scope and supervision schema in fixtures and align history page sizes.
- [x] 7.3 Verify authenticated Messenger delivery, backup compatibility, rejection of invalid input and room-key sharing in both the library and gateway.
- [x] 7.4 Share device selection across threads and repository generation, checking provider pins, local paths and Windows network shares.
