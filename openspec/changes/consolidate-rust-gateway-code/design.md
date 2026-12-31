## Scope

Reduce repeated Rust logic in the gateway while preserving behavior. Count physical Rust lines in the same source tree before and after, including tests. Keep hand-written public entry points and test scenarios.

## Tool contracts and execution

A compact declaration supplies the ordered tool variants, wire names, keys and reverse lookup. Use compile-time module descriptors to construct the two existing tables. The order and membership of exports and registrations differ. Inferring one from the other or generating them from the retired gateway would couple independent contracts and introduce build work.

Keep the adapters' shared validation and result handling private to tools. Distinguish all-errors, first-error and browser-specific messages. Keep coercion visible where used and leave browser operation inputs unchanged. Convert validation exceptions to failures before dispatch. A true cancellation flag on either supported path takes precedence over a stale false flag. Leave operation-specific permission, URL, secret and host checks in place. If an explicit browser tool policy cannot be decoded, deny the operation. Omitted policy still delegates to the executor.

Validate the browser input on the same typed copy as the other adapters. Keep reading the original browser values after validation. The browser's optional permission object can carry a deny list, a tool map or both. Decode it once. Reject malformed permission containers and deny lists, including when a caller claims consent. Apply the existing disabled-tool alias lookup before any driver call. Preserve calls without a policy, valid session approvals, explicit consent and the default trust level.

## Git and plans

Authorization already parses the bounded Git request. Carry its exact owner, working directory and fields to a private request extractor after the root and grant checks. Keep authentication after the wait and reject an owner change. Keep request-scoped command approval, remote routing, timeouts and cancellation. Avoid replaying sensitive fields through a second JSON encoding.

For plan operations, share the checked checkout and local process setup. Recheck the checkout when gathering review references and require its exact path. Preserve strict decoding of those references. Check cancellation again immediately before merge and before cleanup removes an empty folder. Retain the admission permit for the operation, keep read and mutation options distinct, and preserve review, target and worktree safety checks.

## Team deliveries and restart

The same stored assignment controls the initial claim, steering, terminal review and a saved local recovery. Represent each stage explicitly. Validate the owner, active agent, project, checkout, profile, handoff and goal revision on the current rows. Only queued work compares the exact milestone prompt and client key. A partially completed turn may have changed the milestones itself.

Startup normally marks a running delivery as delivered when its thread is queued for recovery. Before this handoff, withdraw the automatic retry of an interrupted goal follow-up if its assignment is no longer valid. Use the exact running delivery. Old messages on a reused thread must not disqualify another turn. Leave the thread interrupted for manual review. Preserve the current behavior of all other deliveries and do not activate any additional checkpoint recovery workflow.

Use one settlement implementation for ordinary and recovered work. Checkpoint-specific blocked outcomes retain the extra database checks, safe room message and explicit escalation path. A normal provider failure still uses ordinary review. A stop or late result must never post twice.

The restart queue can load running and previously interrupted rows separately without per-thread queries or scanning the growing result for duplicates. The statuses are disjoint and both tables have a unique thread key. Keep the existing running order, attempts, provider handles, and transaction boundaries.

A stop through HTTP and a stop from a tool require the same owner, session and recovery checks. Use the existing stop operation for both. Preserve their distinct room notices and HTTP responses, including the wait for local cancellation and the exception for a tool stopping its own turn. An acknowledgement from a previous paired session must not clear guidance for a replacement. A local interrupt rechecks the thread after the turn drains, so a natural finish cannot produce a contradictory interruption notice.

## Authenticated handlers

An Axum request parts extractor calls the existing origin, token and database checks once for each protected handler. A separate owner extractor uses the meeting service's own authorization. Keep path decoding ahead of the check when it originally came first. In chat handlers, use the same authentication step before reading the body. Preserve chat-specific upload limits, timeouts, path validation and session checks. Send the interrupted edit fixture through the router so it exercises the same extractors. Reuse the current body parser, limits and error shapes for immediately parsed bodies. Leave handlers with unusual parsing order, public discovery, viewer credentials or additional admission gates in control of those steps. The Git route still checks the owner after approval.

Escaped path values in the channel, plugin, store, consent, agent integration, maintenance and job routes use identical rules for percent escapes and UTF-8. Reuse a strict component decoder and the existing bad-URL response. Preserve the point of validation relative to authentication, body parsing and the special webhook and callback endpoints. Split paths before decoding individual identifiers. An escaped slash inside an identifier must stay part of that identifier.

Some routes duplicated the shared body parser’s exact unsupported media error. Forward the parser response once. Keep the JSON charset conversion local to routes that already required it. Preserve cancellation and timeout handling and empty responses to DELETE.

Thread control uses the common adapter validator, with the original error prefix. Keep the halt check before the action. List, creation and pull-request operations have their own rules. For existing threads, check the ID and any required prompt before retrieving the thread and disclosing any data. Stop and delete share closing a provider session. Keep send and interrupt checks separate from the path that starts a fresh session. The native tool advertises the same twelve actions as the archived gateway. It retains one additional field, `runtimeMode`. Neither interface includes the retired approval action or its two fields. Treat missing IDs as absent. An interrupted or finished provider session can be missing on a saved thread. Stop and delete must skip the provider in this case, interrupt must report no active session and the next send must replay history on a fresh session.

For thread updates, copy only the editable fields present in the validated request. A title edit omits the model. A provider switch can explicitly clear the previous model, effort and provider session so the next run uses the new provider’s defaults. Keep the owner and saved agent checks ahead of all writes. Share the ordinary text fields between HTTP and the thread tool. HTTP accepts explicit resets of those fields. The tool preserves null pull request metadata when a Git operation returns partial results. The HTTP handler still validates provider, persona and skill changes separately.

## Retired architecture code

The gateway retired its architecture page in favor of floor plans. The former route and storage service are absent from both module trees. Their files were restored in a checkpoint, so a source scan reports two endpoints that callers cannot reach. Remove only those two uncompiled files and refresh the source inventories. Preserve the existing schema, migration history, diagram tool, floor plans and render-result handler. Use the isolated binary fixture to test that authenticated reads and writes return 404 without touching storage. Recognize the two shared launchers when the source inventory classifies tests. Keep the existing review status of every candidate. A reference in a test file alone does not establish that the route was tested.

The shared test launcher can also serve the filesystem, reminder, assistant profile, code graph and screen sharing tests. Reuse the same directory and secret on restart, provide only the explicit fixture environment, use the offline extractor for the synthetic graph project and exercise only simulated screen sharing. Keep the store tests in the application that explicitly installs a store with a denied request authority.

## WebSocket admission

Write either HTTP handshake response under the same deadline and shutdown guard. Continue only on an accepted upgrade. If a valid user identity exists, check it against the current authority. A denial there is final. A supplied token without a user identity may still identify a paired node. Keep anonymous connections available for later authentication. Reuse one public rejection message and bounded close sequence for an invalid credential and a denied identity. Each test opens its own in-memory connection and verifies the order of the frames.

The WebSocket handler currently clears authentication by client ID after the user lookup reports failure. A superseded check can therefore clear a newer login. Match the outbound channel and generation under the hub lock before applying a result, sending a denial or clearing a binding. Snapshot the old session for the terminal error at the time of reauthentication. Preserve the post-admission check on paired nodes. Tests pause the lookup, change the login or the connection, then complete the stale lookup.

## Chat persistence

A single file change currently reads, scans and potentially updates the same state three times in a row. A batch has another copy. Read and update the review list at most once inside each transaction. Deduplicate by path and keep an existing review decision. Keep the low-allocation single-frame path, batched inserts, stream limits, and ownership and cancellation checks. The final message still commits the lifecycle state and releases its lease before subscribers can see it.

Describe each frame's effect on the stored replay statistics once. Single writes, batches and reconstruction from the log must agree on byte counts, rollback, provider data and the last special frame. Retain the high water mark for non-stream events. Keep the existing client representation and publish only committed frames in order.

The two live stream callbacks share one owner for encoding, byte reservations, persistence, timeout detection, WebSocket notifications and delivery. Keep a single frame off the batch allocation path. Acquire the ordering lock before spawning work so a cancelled caller cannot start a late write. A started write holds that lock until the worker replies. Filter provider approval responses and avoid saving a steering receipt twice. Notify clients only after persistence succeeds. A slow reader can still detach and replay.

## History

Keep the common incremental check for ordinary messages in one place. A first assistant reply requires an open user row. User messages must fall back to rebuilding the log if text is still pending. Tool calls, multi-part records, persona changes and complex histories still use the full projection. Verify ordinary appends by comparing them with a rebuild.

Both message window readers need identical limits and offsets, the same visibility predicate and the same public persona fields. Keep direct serialization for the common owner page. Shared history must still exclude private details, and HTTP still checks that the reader exists. Recheck access and the latest cursor inside any write transaction that repairs history. A hidden inline terminal receipt must never shift a prompt target. A page that ends early because of its stored byte limit must leave live text and tool calls for a page containing the end of the conversation.

## Filtered Rust tests

Cargo reported a successful test build while the filtered test runner rejected the executable in the package-specific output directory. Accept only the debug dependencies directory or the gateway package's debug build output directory with a directory hash matching the executable. Require one artifact for the expected manifest, native library and test profile. Keep the existing checks for canonical paths, regular files and isolated test copies.

## Failures found during verification

Use the same node predicate for pinned and unpinned routing. A repository generation request previously chose the first capable device, then discarded it when the provider was pinned to a later device. Match the repository and provider pins during selection. Reject conflicting pins. Skip gateway and empty device IDs. Keep the local path guard and exact provider type match for generation, the named account behavior for threads and all credential, owner and permission checks at dispatch. Share Windows drive and network root recognition with paired path validation. A POSIX path still accepts a non-Windows host. A provider family accepts its advertised accounts, while a specific account must never match a different named account. Check Windows paths before choosing a pinned device. Resolve the closest repository boundary with the current owner taking priority at equal paths. A different user's nested repository cannot supply a device or inherit a parent device. Do not copy other users' repository details into a turn.

Use the existing authenticated Messenger envelope on both sides of device delivery. Match the recipient key selected by the sender and keep the existing integrity, one-time key consumption and sender checks. Use the [Matrix data exchange formats](https://spec.matrix.org/latest/olm-megolm/megolm/#data-exchange-formats) for exports and signed sharing. Keep older native backup imports distinct from live messages, verify signatures on signed keys, and test a real local exchange plus the independent export fixture. This work does not replace the protocol or claim compatibility with every client.

The pull request summary test must use the existing bounded command authority, with no change to production permissions. Read the one-line commit list with the permitted Git revision-list operation. Keep the existing fallback for an unavailable range. Use the migrated SQLite schema in supervision tests and exercise the isolated-session check. Request the same window on both paths in the history comparison.

## Application checks

Exercise chat against the loopback model and the real tool menu. Request file listing through tool discovery, confirm that it becomes available, and keep the original file and directory assertions. Share login, fresh chat creation and pending consent handling for write, patch and terminal tests. Keep each side effect and decision at the test site.

The existing start handler creates a reserved execution session for an idle thread without a chat. A send before start still conflicts. Check both cases and prove that the private execution cannot be opened through the personal session route. Retain the separate checks for a user-supplied session and for resume.

The paired device test uses the real database migrations, including credentials. Forgetting the disconnected device must remove both its grants and its credential. The Messenger timeline fixture must capture the native room key before sending the event, matching the existing production send order. A later key belongs to a later message. Keep the existing message and access checks.

The remote startup test checks both an idle thread and unbound, interrupted threads. A first start creates a private execution session for an idle thread. An interrupted thread without an execution session must still stop before local provider setup. Compare an owned child directory, a sibling directory and a directory registered to a different owner under the same interrupted state. A missing paired device and a missing execution session have different public errors.

## Additional duplication found during verification

Keep the paired event source lookup and browser delivery under the hub lock. Both paired events and UI commands can use the same recipient selection. An authenticated browser without a selected chat receives its owner's events. A browser bound to another chat does not receive events for a specific chat. Keep the existing empty session behavior and the generation check on queued frames.

Plan creation authenticates before parsing options. Instantiation, resume, apply and cleanup validate their input first. Reuse the existing request extractors only in their original order. Preserve the default that applying a plan also cleans it up. Share the integration failure responses while keeping the distinct busy message for inspection.

The terminal assets are duplicated in test constants solely to detect byte changes. Record the SHA-256 digests of the independent expected strings using the gateway's existing test dependencies. Compare the scripts with the independent strings before removing them. Keep the character counts, UTF-8 byte lengths, final newlines, lookup tests and guard checks. Leave the packaged scripts untouched.

## Binary test isolation

Use one test helper for the chat, thread, paired device, WebSocket and plan suites. The contract test build supplies its isolated gateway executable. A standalone gateway package build keeps its usual executable and server guard. Each test keeps its own directory, database, environment overrides and restart policy. Disable network update checks except when a test supplies a local mock registry. Accept only a ready event with a valid local listener, drain the output through shutdown, and reap a failed child before reporting a startup error. Register the existing plan suite with the same contract runner. Leave the live server and its single-instance checks unchanged.

Keep the standard route fixtures in the Rust gateway tests. The suites that only need startup and cleanup can share one directory and process owner per test. Keep their setup explicit, including the marker file, local model settings and command search path where required. Register a single contract test target with the existing suites as separate modules. Suites that simulate a restart or terminate their own process retain those operations.

Use one shutdown helper in the in-process application tests. Wait for the test server to finish under the existing ten-second deadline before removing its fresh directory. Honor any dedicated lifecycle checks and shorter timeouts. Avoid changes to existing on-disk directories. Keep each client timeout explicit.

## Consent and interrupted requests

Retain the two scan strategies for batch approval. The operation-owned cursor stops at a captured sequence boundary. The session cursor tracks skipped entries and enforces a separate claim limit. Only the transition after selection is identical. Under the existing queue lock reuse the normal decision claim to remove the entry, stop its timer, record the decision and notify subscribers once. Keep the manager identity check, expiry check, individual-only exclusion, reason, timestamp and finalization behavior unchanged.

Keep separate tests for provider rejection and cancellation. Share the fake provider session and verify each replay delivers its own message and just one receipt. Share pending store authorization setup while retaining separate abandonment and explicit cancellation tests.

Consent route tests build an independent database and manager for each case. Each test supplies its own ownership check, audit handler or access callback where these differ. Store tests share the setup for a request that stays pending and a blocking worker whose caller has gone away. Keep the order of cancellation, release and shutdown in each test.

## Verification

Compare ordered tool data with the starting revision. Exercise cancellation, failure, permission and successful calls, Git authorization and plan operations in local fixtures. Share fixture setup only where independent cases keep their own state, actions and assertions. For ownership and lifecycle tests, pass the original database and root paths into a common configuration. Use a fresh loopback socket and separate session for each WebSocket test. Keep failure, consent and shutdown assertions at the call sites. Run Rust checks using the repository runner. No full migration or cutover claim.
