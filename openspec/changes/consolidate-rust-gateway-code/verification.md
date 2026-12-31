# Rust gateway cleanup

The changes remove **6,770 Rust lines** across 105 files. The largest savings came from defining tool mappings once, sharing chat and thread handling, and giving tests a common way to start and stop a gateway.

## What the count includes

| Location | Net change |
| --- | ---: |
| `packages/gateway-rust/src`, including unit tests | −5,292 |
| Gateway integration tests and contract tests outside `src` | −1,550 |
| Messenger crate, including compatibility checks | +72 |
| **Rust total** | **−6,770** |

The initial count was 506,440 lines. The per-file snapshot captured 506,448 shortly afterward. Applying only this cleanup to that snapshot gives 501,156 lines in `packages/gateway-rust/src`. The workspace count reached 501,515 because ten unrelated files grew by 359 lines during the work. The comparison includes added and deleted files. It excludes unrelated edits in the workspace, generated documentation and JavaScript tooling.

About 147,100 lines, or 29% of this tree, belong to dedicated test files or inline test modules. This estimate includes nested modules guarded by `cfg(test)`. Some shared test helpers fall outside the estimate. The four largest directories, `services`, `runtime`, `routes` and `tools`, account for about three quarters of the tree.

Repeated lines fell from 4,161 to 1,904, down 54% across `packages/gateway-rust/src`. Both counts keep unrelated files at their current contents. The scan trims lines, skips blanks and line comments, and looks for repeated runs of at least 14 identical lines. It counts each line in a later copy once. Shorter matches and equivalent code with different spelling are outside this measure.

## Behavior checked

- The same 93 tool names, 142 exports and 98 registrations appear in the same order with matching keys, modules and gates. Tests cover invalid browser policies, alias denials, explicit grants and conflicting cancellation flags.
- Chat tests exercise rollback, replay, file decisions and history limits. Recovery tests check late stops, stale logins, owner changes, paired devices and restart behavior.
- A title edit preserves the thread’s model. A switch without a replacement clears the old model, effort and provider session. Tests verify the request sent to the runner and the stored SQLite row.
- The retired architecture files had no active module or mount. The binary test verifies that the old URL leaves an existing diagram untouched.
- The test inventory still distinguishes tests that launch the gateway from tests that run inside the application. Regenerating the repository inventory also picked up earlier changes elsewhere in the workspace.

## Verification

The gateway compiled with tests enabled. Formatting and whitespace checks passed for the changed Rust files. Both API inventory checks passed. The focused runs below overlap, so the counts should be read separately.

| Check | Result |
| --- | --- |
| Gateway unit tests | 1,069 passed, including all 31 new source tests. One host-dependent test was ignored. |
| Shared consent and store fixtures | All 26 passed again in a single test thread after the last setup changes. |
| Application routes | 93 passed, including two new cases for malformed paths and response formats. |
| Chat, thread, credentials, WebSocket and tool contracts | 129 passed. A later thread run passed 14 cases including the saved agent settings check. |
| Standard routes and plan contracts | 45 and 20 passed through isolated gateway processes. |
| Messenger library | 53 passed. |
| Test runner and inventory tooling | 25 and 53 passed. |
| Offline tests against a fixed copy of the source | 43 passed. The runner verified unchanged inputs. All 105 Rust files in the cleanup matched the snapshot, including the two deletions. |

The application run omitted two cases that bind on all interfaces or attempt an outbound Git fetch. The offline Git tests use temporary repositories and local substitutes for remote commands. The ignored Linux test needs access to its host’s control-group data through a cgroup v2 mount. These focused checks leave the full release suite and deployment outside the scope of this change.

## Source reviews

The read-only review check flagged 50 of 72 comparisons after the project’s review records changed during verification. The offline run covered all 30 distinct tests currently linked to them, four more from the earlier review list and nine Git, plan and team delivery cases. Of these 50, 29 also differ using the starting files and 21 differ only with the cleanup applied. That comparison holds the other workspace files and the review records fixed. A passing test does not renew a source review. This cleanup leaves those records alone.
