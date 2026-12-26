# Rust gateway replacement board

Checkpoint: 2026-11-13. This board tracks dependencies, not a parity claim. The
production gateway remains TypeScript until the standalone Rust replacement gates
in `gateway-rust-migration.md` pass and activation is separately authorized.

## Baseline

- `native-coverage.json`: 388 entries: 295 labeled verified, 9 implemented, 59
  partial, 25 absent. These labels are not a current gate-verified count.
- Live reconciliation: 64 source hash drifts, including 14 labeled verified;
  one missing reference and three new live candidates. Evidence:
  `.jait/artifacts/gateway-rust/source-reconciliation-20261113.json`.
- `node tests/contract/run.mjs coverage` failed on eight changed source files
  and two unmapped tests in the existing working tree. It reported 1,458 verified
  test declarations and 1,913 pending requirements; neither figure measures API
  or production readiness. Do not refresh fingerprints without behavior review.
- The last historical full source-bound checkpoint documented in the migration
  guide is not evidence for the current source snapshot. The incomplete,
  heuristic API inventory cannot yield a reliable tested API percentage.

## Source-integrity audit on `62301b42`

This later audit is not a replacement checkpoint or new coverage credit:

- The native ledger declares 405 source paths but contains 393 component records.
  The reference inventory has 430 paths, of which 37 lack a ledger record.
  Filesystem discovery finds 451 source paths: another 21 are absent from both
  inventories, making 58 current sources without native component records.
  The 263 verified labels include 59 changed reference hashes; there is no
  current passing frozen checkpoint in the local evidence.
- The reference inventory has 3,741 declarations, including two retained ones.
  Of its 1,441 recorded verified declarations, 152 are in changed test files.
  Counting the retained declaration previously omitted by the progress audit
  does not add a reviewed mapping. Drift affects 60 active test files and 109
  source files; both retained archive fingerprints match.
- Native preflight fails before compilation. Missing records, live source-name
  drift and unsupported statuses now fail validation, even when declared
  denominators match.

The ledgers and their hashes remain unchanged. Review source drift and missing
mappings before repairing claims, then capture current reference evidence and
pass frozen validation. Static API/test mappings do not satisfy these gates.

## Coverage claim gate

### Live source review on `57cc0263e`

The native source preflight matched 514 TypeScript paths. The governed API
inventory matched 737 entries across HTTP, WebSocket and background services.
The full coverage audit and replacement readiness checks remain pending.
Preflight execution `01a279df-9ee1-7b57-9309-4f83f4b78c0a`.
[Local verification workflow](map/release-deployment-rust.md#local-rust-verification) ·
[Governed API inventory](../packages/gateway-rust/docs/api-inventory.md).

The literal scanner picked up the saved-approval list and bulk removal routes
and the Teams passkey route. Its Rust-only candidates for single-approval removal
and browser profile settings correspond to a typed Fastify `delete` call and a
multi-method `route` registration. The governed scanner maps both forms.
[Reference approvals](../packages/gateway/src/routes/consent.ts#L67) ·
[Reference profile routes](../packages/gateway/src/routes/browser-profiles.ts#L18) ·
[Reference Teams route](../packages/gateway/src/routes/messenger.ts#L177) ·
[Approval settings caller](../apps/web/src/components/settings/ToolApprovalsSettings.tsx#L21).

The committed Rust browser handlers mount profile access, navigation, snapshots,
waiting and inspection. The managed Preview fixture covers live target ownership,
sharing, navigation and rejection of requests from other sessions. Click review,
recording, and task and workflow execution still need standalone evidence. The
TypeScript loop, history, click, recording and workflow suites passed 196 tests
on this reference (`01a279de-4374-76f7-a140-2af9ab24de8b`).
[Rust browser handlers](../packages/gateway-rust/src/runtime/browser_tools.rs) ·
[Managed Preview fixture](../packages/gateway-rust/tests/binary_session_routes.rs) ·
[TypeScript click tests](../packages/gateway/src/tools/browser-fast-click.test.ts) ·
[TypeScript recording tests](../packages/gateway/src/tools/browser-record.test.ts) ·
[TypeScript workflow tests](../packages/gateway/src/services/browser-workflows.test.ts).

The TypeScript checkpoint query bounds model replay from the first retained
message. Rust loads owner-scoped checkpoints from imported Node history. It
also recognizes a checkpoint anchored to a native user message for gateway-owned
model calls. The turn validates the full replay history and reserves earlier
tool IDs before reducing the provider request. External provider sessions use
their recovery history. Native admission and UI projection still count the full
journal against their storage limits. Generating new summaries and continuing
past those limits remain open.
[Reference checkpoint replay](../packages/gateway/src/routes/chat.ts#L3837) ·
[Rust journal bounds and replay](../packages/gateway-rust/src/runtime/chat_store.rs) ·
[Rust model history validation](../packages/gateway-rust/src/runtime/chat_turn.rs).

### Integration reconciliation — 2026-12-10

The shared `integration/main-20261210` source has 457 gateway source paths.
Conservative recapture now records all 457 in both inventories: 64 newly
inventoried native components are explicitly `unreviewed`; 61 changed reference
files lose verified native credit while retaining their historical reviewed
hashes and evidence. The remaining 202 verified labels are recorded claims,
not a new frozen checkpoint. No new native credit is awarded.

The current declaration inventory contains 3,877 declarations including two
retained contracts. It retains 1,387 historical reviewed claims: unchanged
declaration text and identical assertion rules can be remapped after line shifts;
changed declarations and absent variant translations remain pending. The source
inventory retains 170 bounded reference reviews. Obsolete native/reference
review entries are retained as invalidated history, not silently re-pinned.

Regenerated fixtures follow the current test source. Reference expectations were
reviewed for notification instructions, shared title collection, team handoff
authority, result links/change fields, catalog page ownership, explicit context
overrides and meeting-note tools. These are harness/reference repairs, not proof
that the corresponding native production paths are complete. Fresh reports and
the coverage claim gate are still required before accepting this reconciliation.

Before selecting a port or reporting progress, reconcile the
[native component ledger](../packages/gateway-rust/native-coverage.json) with live
source. Several TypeScript files can map to one canonical Rust module. Reuse that
module and award coverage only for supported behavior. Track native components,
reconstructed contract tests, and cutover readiness independently.
Use the [local Rust verification workflow](map/release-deployment-rust.md#local-rust-verification)
for preflight, queued builds, and frozen validation.

### Test-only source candidates

The inventory on `a12aafa0` includes three unmapped test helpers. Their callers
establish these dispositions. Keep the entries in the governed denominator
while reviewing the inventory rules. These dispositions award no native credit.

- `routes/plan-runs-crash.fixture.ts` serves only the abrupt-process regression.
  The test starts the child, waits for an active worker and sends `SIGKILL`.
  Rust verifies abrupt interruption using a running provider request in the
  composed gateway and then restarts against the same database (`732f5ead`).
  [Reference fixture](../packages/gateway/src/routes/plan-runs-crash.fixture.ts) ·
  [Reference caller](../packages/gateway/src/routes/plan-runs-restart.test.ts#L59) ·
  [Rust recovery test](../packages/gateway-rust/tests/binary_plans_routes.rs).
- `surfaces/browser-bench/fixture-site.ts` supplies a test storefront to the
  browser benchmark and speed integration test. The storefront is outside the
  supported gateway runtime. Browser interaction and performance remain separate
  verification items.
  [Fixture](../packages/gateway/src/surfaces/browser-bench/fixture-site.ts) ·
  [Benchmark caller](../packages/gateway/src/surfaces/browser-bench/browser-flow.bench.test.ts#L5) ·
  [Speed test caller](../packages/gateway/src/surfaces/browser-speed.integration.test.ts#L4).
- `surfaces/browser-bench/flow.ts` orchestrates the synthetic shopping journey
  and computes timing summaries for those two tests. The journey and timing
  helpers are test infrastructure. The browser tools they exercise still require
  their own contract and performance evidence.
  [Harness](../packages/gateway/src/surfaces/browser-bench/flow.ts) ·
  [Benchmark caller](../packages/gateway/src/surfaces/browser-bench/browser-flow.bench.test.ts#L6) ·
  [Speed test caller](../packages/gateway/src/surfaces/browser-speed.integration.test.ts#L5).

### Route candidates from the literal API inventory

The refreshed [literal API inventory](gateway-rust-api-inventory.json) found
three additional shared routes. The two tool-approval routes have matching
owner-scoped handlers and use the same path as the settings client. The Teams
passkey route has matching registrations and a Rust binary fixture for
validation, owner scoping, and unavailable reauthentication. [TypeScript
approvals](../packages/gateway/src/routes/consent.ts#L67) · [Rust
approvals](../packages/gateway-rust/src/routes/consent.rs#L234) · [Settings
client](../apps/web/src/components/settings/ToolApprovalsSettings.tsx#L21) ·
[TypeScript passkey](../packages/gateway/src/routes/messenger.ts#L177) · [Rust
passkey fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs#L3410).

| Candidate | Source disposition |
| --- | --- |
| `DELETE /api/consent/tool-approvals/:toolName` | The TypeScript route uses a generic parameter and the Rust route has the same path. Include it in the shared approval contract. [TypeScript route](../packages/gateway/src/routes/consent.ts#L91) · [Rust route](../packages/gateway-rust/src/routes/consent.rs#L238). |
| `GET` and `POST /api/browser-profiles` | The TypeScript route declares both methods in one registration, as does Rust. Include both methods in the shared browser profile contract. [TypeScript route](../packages/gateway/src/routes/browser-profiles.ts#L18) · [Rust route](../packages/gateway-rust/src/routes/browser_profiles.rs#L388). |
| `PUT /_matrix/client/v3/rooms/:room/send/m.reaction/:txn` | A local test homeserver receives a Matrix reaction and delays its response so the test can check stale acknowledgements. Treat this candidate as an upstream fixture. [Rust test](../packages/gateway-rust/src/routes/messenger/reactions.rs#L289). |

### HTTP and WebSocket reconciliation

On 2026-12-09, the API inventory freshness check passed on an archived
`fd0f282f` checkout (`01a259eb-9d3f-731f-a543-622ba8afac20`). The working-tree
check stopped at eleven unreviewed route candidates in
`routes/auth-methods.ts::registerAuthMethodRoutes`
(`01a259ea-121f-7e16-a6eb-ad1741bcefc5`). Review their mounts and client callers
when reconciling that source. The working-tree governed preflight still found
430 reference paths against 405 ledger entries and changed reference sources
(`01a259ec-08f6-7a13-a599-d7a2a259fbdf`).
The live rerun `01a25a2e-4ab9-7d4e-97e9-2484aeea71f7` reproduced both
failures. The eleven candidates in the working-tree sign-in change are
client-facing routes. `GET /api/auth/methods` provides capabilities to the
login and settings screens. A configured browser origin enables account-method
listing and the five passkey routes for enrollment, deletion and login.
A configured OIDC provider enables the four routes for starting login, linking,
unlinking and receiving the provider callback. The Rust auth router has no
corresponding mounts. The reference suite covers origin and password checks,
challenge consumption, account linking and login, callback verification and
provider endpoint restrictions. The subsequent main integration `d9f645eb`
committed the reference. The refreshed API inventory lists these eleven routes
and `GET /api/sessions/agent-chats` as missing in Rust. The latter is an
owner-scoped list consumed by the web app to populate agent chat previews.
The inventory freshness check and all 12 route scanner tests passed
(`01a25a46-8761-7a1d-89e1-734692e73232`). The inventory suite's HTTP completeness
assertion still fails for the 12 missing routes
(`01a25a45-3766-78cb-82c4-01e06bfcf362`).
[Agent chat route](../packages/gateway/src/routes/sessions.ts#L152) ·
[Web consumer](../apps/web/src/App.tsx#L850).

The Rust agent-chat listing now uses the same profile join, owner and active
status filters, and newest visible message preview as the reference. The
standalone test passed on the frozen `b74ae20e` snapshot with the three route,
service, and fixture files matching the committed change
(`01a25a49-64e3-7ac8-8106-59fb567a365a`). Inventory freshness and all 12 route
scanner tests passed after mapping the fixture
(`01a25a58-f5ec-7466-884f-f9a655e36ee8`). The inventory now lists 11 missing
HTTP parity gaps, all for sign-in methods. Nine routes are absent. The two
mounted GET routes return no-store responses. Account methods lists stored
passkey summaries for the signed-in user and reports no configured OIDC link.
Discovery reports both methods as unavailable until their sign-in flows are
usable. Both rows are marked incomplete in the inventory. All four standalone
auth tests passed against the matching Rust diff
(`01a25a6a-87b4-7f2f-a78b-9023fd3f5a3a`). The inventory freshness check
and all 12 route scanner tests passed (`01a25a6c-4152-7822-b315-f131277ebe7f`).
The completeness assertion still reports all eleven sign-in gaps
(`01a25a6b-3494-7662-b93c-3f64722ffb10`). The remaining WebSocket row is
`session.closed`, which appears only in the shared event type declaration. The
reference has no sender and the reviewed clients have no handler. It stays
visible as a candidate with that disposition. Inventory freshness and all 21
WebSocket scanner tests passed (`01a25a5c-06c8-72aa-820c-d6cfe5e9e8b9`).
[Composed session fixture](../packages/gateway-rust/tests/binary_session_routes.rs) ·
[Shared event declaration](../packages/shared/src/types/message.ts#L111) ·
[Generated WebSocket inventory](../packages/gateway-rust/docs/api-inventory.md#ws-message-candidates-heuristic).
[TypeScript route registration](../packages/gateway/src/routes/auth-methods.ts) ·
[Reference tests](../packages/gateway/src/routes/auth-methods.test.ts) ·
[Web login consumer](../apps/web/src/components/auth/alternate-sign-in.tsx) ·
[Web settings consumer](../apps/web/src/components/settings/SignInMethods.tsx) ·
[Rust auth router](../packages/gateway-rust/src/routes/auth.rs).

Rust also mounts passkey removal when the browser origin is configured. It
requires that exact origin and the current password, then deletes only the
signed-in user's credential if the verified password hash is still current.
All four composed Rust auth tests passed against the matching diff on `7022ff1d`
(`01a25a76-09c3-74ad-95c6-f1883377f928`). All 11 TypeScript sign-in tests
passed, including the matching removal contract
(`01a25a76-f0e4-79fa-acb0-574dcf51308a`). The inventory maps the DELETE route
to the composed test. Eight sign-in routes are absent and both GET routes remain
incomplete until enrollment, login, and OIDC behavior are available.

The four Rust passkey registration and login routes passed the composed
binary auth suite, including single-use challenges, required user verification,
authenticator extensions, persistence and concurrent counter updates. The
five auth tests passed in the test phase of
`01a25a95-56e6-78a8-ba63-812999d94f0f` before Clippy reported a separate
chat-trace lint. Chromium exercised enrollment, login and deletion in the
shipped web UI. The differential also authenticated with a TypeScript-enrolled
credential after restarting into Rust, then with a Rust-enrolled credential
when restarting into TypeScript on the same origin and database
(`01a25a99-d94d-785a-a167-d003955b7701`).

Both gateways request attestation `none`, and the web settings client passes
the options directly to the browser. The Rust verifier supports `none`,
`packed` and `fido-u2f`. It rejects the additional `android-safetynet`,
`android-key`, `tpm` and `apple` formats handled by the TypeScript dependency.
This keeps verification closed for unsolicited attestation formats outside the
supported browser flow. The four passkey routes are mapped to the composed
test. Four OIDC routes and the OIDC-dependent behavior in both mounted GETs
remain open.
[TypeScript registration options](../packages/gateway/src/routes/auth-methods.ts#L144) ·
[Rust registration options](../packages/gateway-rust/src/routes/auth/passkeys.rs#L253) ·
[Web registration consumer](../apps/web/src/components/settings/SignInMethods.tsx#L82) ·
[Chromium contract](../tests/e2e/sign-in-methods.spec.ts#L8) ·
[Composed auth contract](../packages/gateway-rust/tests/binary_auth.rs).

Rust now mounts all four configured OIDC routes. The two discovery routes
report the configured provider appearance and the current issuer's account
link. The composed auth suite passed all seven tests with the request guards
in TypeScript order, and both signed-provider fixtures passed
(`01a25abc-f45e-79c8-87ae-29388726d6e1`). The reference sign-in suite passed all eleven tests
(`01a25abe-f022-7ec5-8a30-7fea3273fab4`). The two-gateway differential matched
discovery, callback redirects and headers, gateway and route origin rejection,
and authentication error precedence. Each gateway saw the other's unlink after
restarting against the same migration 91 database. The test kept a separate
issuer's link intact (`01a25ac0-7eda-7629-870a-97aba4a80300`). Positive signed
callbacks use an in-process provider fixture. The binary differential exercises
the HTTP boundary and persisted state. Inventory freshness and all 74 inventory
tests passed (`01a25ac1-0371-757a-9be1-b1859c1f0ff9`). The generated inventory
maps all 497 HTTP routes and all 36 background services to binary tests. The
WebSocket inventory retains `session.closed` as the declaration-only candidate
reviewed above. A follow-up differential found six origin, authentication and
cache-header mismatches across passkey and account-method routes. Commit
`4dee2dd6` applies the gateway guards before sign-in handler validation. All six
responses matched in the rerun, alongside the seven standalone auth tests and
the OIDC cross-gateway restart check (`01a25ac9-87af-746d-aa10-0b2fb551f1e0`).

Both gateways reject redirects and require configured HTTPS provider hosts.
Rust also rejects nonpublic DNS answers, pins each connection to the checked
addresses, skips environment proxies and caps provider responses at 1 MiB.
These restrictions apply only to server-to-provider traffic. The web client
continues to consume the same authorization URL and callback status. Rust also
checks that the reauthenticated password hash is still current at the link or
unlink write. A password change while the provider page is open requires the
user to restart the linking flow. The issuer, ownership, stale-password and
idempotency SQL checks passed (`01a25ab4-d77a-7e79-8ec2-dfa71cd1f578`).
[TypeScript OIDC provider and routes](../packages/gateway/src/routes/auth-methods.ts) ·
[Rust provider transport](../packages/gateway-rust/src/routes/auth/oidc/provider.rs) ·
[Rust identity storage](../packages/gateway-rust/src/services/users.rs) ·
[Web settings client](../apps/web/src/components/settings/SignInMethods.tsx).

The sign-in SQL schema is already in the embedded Rust plan as migration 91.
Regenerating against the live reference changed only the source digest. The
freshness check passed for all 91 definitions
(`01a25a5c-22f8-7dd8-bd26-bcc468e62153`). The passkey and OIDC flows described
above use that schema. Passkey verification consumes its
challenge even on failure, stores the credential public key as base64url and
compares the previous signature counter before updating it. OIDC links use the
issuer and subject pair, with at most one identity per issuer and Jait account.
The reference checks state, nonce and ID token signatures, restricts discovery
and provider endpoints to configured HTTPS hosts, and rejects redirects on
server-side requests. Login, registration and refresh use the same session
issuer, with a Secure cookie when `JAIT_AUTH_ORIGIN` is HTTPS. Rust applies
that policy to the existing session routes in `449e31e2`. All three composed
auth tests passed against the matching diff
(`01a25a5e-bb89-764d-92e6-7c3f5c30dac5`). The four focused TypeScript auth
suites passed all 23 tests on `449e31e2` (`01a25a6b-4f61-7fc6-b21b-f7be79219c92`).
[Migration 91](../packages/gateway/src/db/migrations.ts#L1896) ·
[Reference account-method storage](../packages/gateway/src/services/users.ts#L108) ·
[Reference session issuer](../packages/gateway/src/routes/auth.ts#L59).

On `452302fc`, the 20 focused TypeScript sign-in and session tests passed.
The governed preflight in the same execution reported 61 issues
(`01a25a49-b69a-773a-bf54-83c63adb986b`). A path comparison found 396 distinct
ledger references, a declared denominator of 405 and 430 governed reference
paths. The difference is 34 inventory paths without a ledger reference,
primarily plan orchestration sources, with no ledger-only paths
(`01a25a4b-5169-7731-a65e-48639263b9a6`). The source inventory still needs a
separate review for the newly committed sign-in sources.

The source inventory includes these test support files. Keep them available as
reference evidence and exclude their processes and fixture interfaces from the
production replacement scope.

| Inventory candidate | Supported behavior to verify |
| --- | --- |
| [`routes/plan-runs-crash.fixture.ts`](../packages/gateway/src/routes/plan-runs-crash.fixture.ts) | The [restart test](../packages/gateway/src/routes/plan-runs-restart.test.ts) launches this child so it can kill a running plan worker. Verify persisted plan state and recovery through the real routes after a Rust gateway restart. |
| [`surfaces/browser-bench/fixture-site.ts`](../packages/gateway/src/surfaces/browser-bench/fixture-site.ts) and [`surfaces/browser-bench/flow.ts`](../packages/gateway/src/surfaces/browser-bench/flow.ts) | The [browser benchmark](../packages/gateway/src/surfaces/browser-speed.integration.test.ts) uses a synthetic site and compares calls through Jait with raw Playwright. Verify the browser tool contracts and measure their performance on the composed Rust gateway. |

The browser speed suite measures heavy snapshot and overlay handling, field and
click latency, redirect settling, popup adoption, modal detection, and small
page responsiveness in the in-process and Node bridge runtimes. The browser-control contract
suite uses synthetic page adapters to assert visible-tab selection, cursor
movement, guarded field operations, and cancellation in the TypeScript helpers.
Use those scenarios as the reference for a native composed comparison. The
adapter tests supply no Chromium timing or native execution evidence.
[Speed scenarios](../packages/gateway/src/surfaces/browser-speed.integration.test.ts) ·
[TypeScript driver](../tests/contract/drivers/browsercontrol.ts) ·
[Reference assertions](../tests/contract/tests/gateway_browser_control.rs).

On `732f5ead`, source comparison found 393 committed ledger references and 37
unmapped inventory paths. The working ledger had 396 references and 34 unmapped
paths. Both use a declared denominator of 405 against 430 inventory paths
(`01a25dcd-eff3-77b1-a7ef-43b1d2b965b3`).

Preserve observable contracts with differential tests. For intentional changes
to ordering, overload, disconnect, retries, or recovery, record the compatibility
decision and client evidence. Apply the [session ownership design](gateway-rust-architecture.md#session-ownership-and-concurrency)
incrementally. Use the [capacity guide](gateway-rust-capacity.md) to distinguish
connected sessions, active provider turns, and heavyweight effects, and to measure
progress at each load stage. Read the [migration guide](gateway-rust-migration.md)
for gates and the [Rust README](../packages/gateway-rust/README.md) for runtime
commands and checkpoint evidence.

Run `bun run hooks:install` once per clone. It sets `core.hooksPath` to
`tests/contract/hooks`. When the native ledger, `tests/contract/coverage.json`,
or `tests/contract/source-reviews.json` is staged, the pre-commit hook runs
`node tests/contract/run.mjs coverage` and blocks a failing commit. Other commits
only pay for the staged diff check. `SKIP_COVERAGE_GATE=1 git commit ...` is the
reviewed exception. The [contract workflow](../.github/workflows/contract.yml)
runs the same gate on push.

## Chat goal loop execution

The composed session fixture verifies that `PUT /api/sessions/:sessionId/loop/checks`
returns 404 for a different user before validating the list, 400 for a malformed
list from the owner, and 409 for an owned goal without a saved project directory.
The rejected updates preserve the goal metadata. The route saves changes only
when the session is still active and its metadata matches the value read by the
handler. Commit `3c0e1fb2` passed the composed Rust regression and focused strict
Clippy (`01a25e4f-7f51-7167-8ee0-26e77f7ba04d`). The matching TypeScript route
regression passed (`01a25e50-4b04-7295-95d0-4ffec3f2e0ed`). Commit `d569e13f`
normalizes user checks, retains agent checks, clears prior results and retry
state, preserves unrelated metadata, and publishes the owner update. The frozen
tree `49ae13e5` passed the composed regression, formatting, inventory freshness,
and focused strict Clippy (`01a25e70-90b6-7463-9202-5ab0cef84e59`). All 32 matching
TypeScript loop tests passed (`01a25e71-5704-7bdb-9604-27cc798d0506`). The three
changed files were integrated byte-for-byte atop the advancing `main`
(`01a25e77-53af-7fed-b5e9-9c794d54ce78`). Protected-file enforcement still needs
composed evidence.
[TypeScript route fixture](../packages/gateway/src/routes/chat-loops.test.ts#L382) ·
[TypeScript check configuration](../packages/gateway/src/services/chat-loops.ts#L155) ·
[Rust route](../packages/gateway-rust/src/routes/chat.rs#L3791) ·
[Rust route fixture](../packages/gateway-rust/tests/binary_session_routes.rs#L2570).

Commit `4f032c98` captures the protected-file baseline when the owner saves
checks. Stored hashes stay in gateway-private files written by atomic rename.
The session publishes only the digest, count, timestamp and optional Git base
commit after its metadata compare-and-set. Rust pins the workspace and its
local `.git` directory with retained descriptors, disables Git network
protocols and lazy fetching, and bounds Git output to 16 MiB. Gitfiles and
`.git` symlinks use the scoped filesystem fallback. Denied paths and outside
symlinks are excluded. The TypeScript Git selection and fallback digest are
recorded in `01a25e84-6bbd-771e-bb18-50debf224ed3` and
`01a25e7f-7884-74cc-bcf0-ebd5f8711fed`.
The composed capture regression, formatting, inventory freshness and strict
Clippy passed on the commit's tree `c22131f6`
(`01a25e8f-5565-7c72-9c37-4b7b1bd9bc40`). The 32 matching TypeScript tests
passed (`01a25e8f-9b1f-7116-90ab-640d205451f9`). Exact blob integration
preserved the staged patch and working files
(`01a25e96-e440-7e32-9cda-02c92e5e8579`).
[Reference capture](../packages/gateway/src/services/loop-checks.ts) ·
[Rust capture](../packages/gateway-rust/src/runtime/chat_loop_guard.rs).

Commit `80cabaa1` preserves verification metadata across owner pause, resume
and progress checkpoints. Controls return the owner view, including milestones
and saved checks. Clearing the final check retains the selected workspace and
baseline. A non-owner still receives 404, and model-facing results omit hidden
check commands. On tree `12e3410f`, all 14 composed session-route tests passed,
along with formatting, API inventory freshness, strict Clippy for the library
and session test target, and the final frozen source hash check
(`01a25eb6-0a61-7dd9-8d3e-91322539b21f`). Integrating the three verified blobs
preserved the unrelated staged patch and working files
(`01a25eba-49dd-760a-a44c-68ae4d599c10`).

The Rust loop service and tool module have differential evidence at the
component boundary. The composed Rust chat registry has no caller for the
loop tool module. The HTTP pause/resume path wires owner broadcasts and leaves
the wake callback unset. TypeScript resumes eligible loops on gateway startup,
when blocking waits clear and after each continuation settles. Configured
verification checks run through the terminal executor using the chat’s runtime
and node scope. The Rust service currently rejects evaluation of goals with
configured checks. The replacement needs composed evidence for owner-scoped
continuation, tracked waits, protected-file enforcement, hidden result
redaction, cancellation and revision changes during verification.
[Native component review](../tests/contract/reviews/native-chat-loops.md) ·
[Rust pause and resume](../packages/gateway-rust/src/routes/chat.rs#L3618) ·
[Reference wake and shutdown hooks](../packages/gateway/src/routes/chat.ts#L3072) ·
[Reference terminal checks](../packages/gateway/src/services/loop-checks.ts).

## Chat creation runtime posture

Both gateways accept `supervised` and `full-access` on personal and project
session creation. They save the choice under `chat.providerRuntimeMode` in the
session creation transaction and ignore unrecognized values. The web client
reads that state when opening a session and sends the selected posture with the
chat request. [TypeScript personal route](../packages/gateway/src/routes/sessions.ts#L64),
[TypeScript project route](../packages/gateway/src/routes/projects.ts#L554),
[TypeScript session service](../packages/gateway/src/services/sessions.ts#L66),
[Rust session service](../packages/gateway-rust/src/services/sessions.rs#L184),
[web selection](../apps/web/src/App.tsx#L699),
[web send](../apps/web/src/hooks/useChat.ts#L1971).

The native chat send contract remains guarded. An explicit `full-access` send
returns HTTP 400 `RUNTIME_MODE_UNSUPPORTED` before provider preparation. The web
client can open the created session and retain the selection after reloading;
the send response is where the client receives the native refusal. The composed
regression exercises both creation routes, state reads, explicit send refusal,
and rollback when the state write fails.
[Rust send contract](../packages/gateway-rust/src/routes/chat_tests.rs#L430),
[web creation flow](../apps/web/src/hooks/useProjects.ts#L659),
[composed test](../packages/gateway-rust/tests/binary_project_membership.rs).

## Session deletion events

`DELETE /api/sessions/:id` emits the owner-scoped `chat.deleted` event consumed
by the web sidebar. The shared `WsEventType` union also declares `session.closed`.
The live TypeScript gateway does not emit that event, and the client scan finds
only its declaration. The inventory retains it as a declaration-only candidate
outside the supported gateway behavior. Rust follows the live deletion contract.
[TypeScript route](../packages/gateway/src/routes/sessions.ts#L344),
[web consumer](../apps/web/src/hooks/useProjects.ts#L1487),
[shared declaration](../packages/shared/src/types/message.ts#L111),
[session HTTP differential](../tests/contract/tests/gateway_rust_session_http.rs).

## GPT Live transcript persistence

The authenticated Realtime relay stores accepted opening text and finalized,
nonempty turns in a personal `GPT Live` chat. It uses audio-commit timestamps
for late user transcriptions, normalizes user speech, deduplicates final frames
by role, item and content index, and preserves the live transcript frames when
assistant output is interrupted. The owner receives `chat.created` or
`chat.updated` with `transcriptUpdated: true` after a successful write so the web
client can refresh the session. The message page includes the recorded author
for user messages, matching TypeScript's message projection.
[TypeScript message projection](../packages/gateway/src/routes/chat.ts#L2255),
[TypeScript relay](../packages/gateway/src/voice-assistant/service.ts#L134),
[Rust relay](../packages/gateway-rust/src/voice_assistant/mod.rs),
[web refresh](../apps/web/src/App.tsx#L2194),
[composed test](../packages/gateway-rust/tests/binary_voice_assistant_ws.rs).

Rust creates the chat and its first message in one transaction. If the owner
moves the chat into a project while the socket is live, Rust skips subsequent
transcript writes while the chat is in the project. TypeScript's append checks
active ownership, which can still hold after a move. Project sharing can grant
members access to session messages, so the native relay keeps automatic writes
scoped to the personal chat. Transcript entries for task handoffs remain tied
to the outstanding native voice tool catalog work.
[TypeScript append](../packages/gateway/src/services/sessions.ts#L257),
[Rust append](../packages/gateway-rust/src/services/sessions.rs#L298),
[project sharing regression](../packages/gateway-rust/tests/binary_project_membership.rs#L527).

## Owner chat dictation

`POST /api/voice/transcribe-audio` uses saved Parakeet settings for the owner
when the request carries `chatDictation: true`. The web recording hook sends
that flag for the chat microphone and reads `{text}` and the error envelope.
Rust shares the meeting service's endpoint validation, redirect rejection,
response limits and speech normalization. The dictation route allows one
request in flight, uses a 30-second request deadline and returns an empty
transcript for silence. The composed voice fixture covers the authenticated
owner, member fallback, malformed audio, concurrent calls, upstream errors,
redirect rejection, oversized segment arrays and silence.
[Web client](../apps/web/src/hooks/useVoiceRecording.ts) ·
[TypeScript route](../packages/gateway/src/routes/voice.ts) ·
[TypeScript endpoint](../packages/gateway/src/meetings/endpoints.ts) ·
[Rust route](../packages/gateway-rust/src/routes/voice.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_voice_routes.rs).

The three TypeScript dictation tests passed on `6408dbb2` alongside four
reset-credit tests (`01a2568b-a5dc-7c9d-a785-6e440131c3d6`). Both composed Rust
voice tests passed on the hash-matched candidate
(`01a25691-86fa-750a-81db-447c581d59f8`), and both API inventory checks passed
on that snapshot (`01a25694-34cb-7443-a432-cca012161fa4`). That checkpoint
predates the speaker-profile and dictation-learning changes now on `main`.

Ordinary STT validates the requested provider and its configuration before
checking transport availability. The composed fixture compares the `400`
error bodies for missing Whisper, GPT, ElevenLabs and Wyoming settings and an
unsupported provider with the TypeScript route. GPT uses the saved model,
then `OPENAI_TRANSCRIBE_MODEL`, then `gpt-4o-mini-transcribe`. The TypeScript
comparison passed (`01a2569b-6195-73be-90e0-fd0532ef2954`). Both composed
Rust voice tests passed (`01a256a4-9e55-728f-a79a-a6cc40aed9e2`), and both
API inventory checks passed on the same candidate
(`01a256a6-56a0-7cd7-8947-f32ef1026103`). The Rust fixture also saves a
Whisper URL through the authenticated settings route and verifies
that a request with valid settings still returns `501 NOT_CONFIGURED` when the
operator transport is unavailable.

The native binary derives transport grants from operator configuration. The
adapter binds the endpoint and credential to the resolved address and checks
that grant before making a request. For Wyoming, set `HA_URL` and `HA_TOKEN`
in the standalone gateway's environment, with `HA_STT_ENTITY` optional
(default `stt.faster_whisper`). The authenticated caller still supplies the
Home Assistant settings through their saved API keys, as in TypeScript. The
endpoint and bearer token must match the operator grant. This keeps private
network access tied to operator configuration. The web recording hook reads
`text`, `error` and `details`.

The TypeScript reference suite on `19f48f43` passed 14 cases covering the
Wyoming request and exact success and upstream failure envelopes, owner
chat dictation, and meeting recording (`01a256c8-e98a-7fdb-bd44-881c332bfcc5`).
The Rust fixture also exercises rejection of a different saved token or STT
entity. Configured Whisper, GPT and ElevenLabs comparisons remain open.
[Operator-scoped STT transport](../packages/gateway-rust/src/voice/http.rs) ·
[Application wiring](../packages/gateway-rust/src/runtime/application.rs) ·
[Web client](../apps/web/src/hooks/useVoiceRecording.ts).

## Meeting recording route inventory

The API inventory now includes the 18 routes mounted by the TypeScript
meeting recording plugin. On `edfb8bd2`, twelve have method and path source
matches in Rust. `GET /summary-models` passed the composed binary fixture
(`01a256ee-af25-7ad0-8616-46345d33c9e3`) from an isolated build of that
revision. The fixture checks unauthenticated and member access, a missing
endpoint, model filtering with partial settings, and upstream redirect rejection.
Settings `PATCH` and five speaker-profile routes for listing, collection settings,
sample audio, renaming, and deletion were still open at that revision. The
TypeScript dictation route can also learn from speaker embeddings and re-reads
configuration to respect concurrent profile changes.

The settings `PATCH` maps to the owner-only dictation label update. The composed
meeting fixtures passed (`01a256f4-1a36-7755-bdd5-b436a7344795`) and verify
label validation, restart persistence, clearing the label, and omission of the
stored profile and token from settings responses. Inventory freshness and all six
inventory tests passed on the same candidate. All 13 TypeScript meeting and
dictation reference tests passed (`01a256f3-68d6-7ad6-b127-2329004f0ee6`).
Rust dictation enrollment requests bounded embeddings from the configured
Parakeet endpoint, rejects duplicate and dissimilar samples, and checks the
owner and enrollment ID again before saving after a network request. The
frozen enrollment candidate passed all three composed voice tests and all
11 composed plans and meeting tests serially
(`01a25707-d9ec-7e36-aad5-610d998cad90`). Both registration timeouts from
its earlier parallel run passed in the serial run. The four index files
matched the tested snapshot, and the gateway binary hash stayed unchanged
throughout the serial run.

[TypeScript route group](../packages/gateway/src/routes/meeting-recordings.ts) ·
[TypeScript dictation handler](../packages/gateway/src/routes/voice.ts) ·
[Rust route group](../packages/gateway-rust/src/routes/meeting_recordings.rs) ·
[Meeting client](../packages/api-client/src/meeting-recordings.ts).

The native route inventory maps all 18 meeting routes, including the
[participant voice routes](../packages/gateway-rust/src/routes/meeting_recordings/participant_voices.rs).
The [TypeScript job lifecycle](../packages/gateway/src/meetings/jobs.ts) maps to
[Rust job storage](../packages/gateway-rust/src/services/meeting_jobs.rs) and the
[supervised worker](../packages/gateway-rust/src/services/meeting_worker.rs).
The [TypeScript endpoint adapter](../packages/gateway/src/meetings/endpoints.ts)
maps to the [Rust meeting service](../packages/gateway-rust/src/services/meeting_recordings.rs).
These three TypeScript inputs still need governed ledger entries.

Each processing run uses one settings snapshot from admission through the
vault write. Saving a reviewed transcript, retrying a failed job, and restart
recovery read current settings. Speaker collection checks the current owner,
opt-in, endpoint, and enrollment before storing any candidate. The composed
[meeting job test](../packages/gateway-rust/tests/binary_plans_routes.rs)
changes the vault endpoint and token during summarization, then verifies where
the active run, retry, and restart send the note. Rust also rejects corrupt
stored chunk offsets before calling the speech adapter. The test injects the
corruption into storage after a valid owner upload to exercise recovery while
preserving the public upload contract. The three composed meeting tests passed
in `01a259bc-f754-794f-8e4a-ac9735a0fb26`.

## Plan run admission and verification

The [TypeScript create route](../packages/gateway/src/routes/plan-runs.ts)
accepts a worker count from 1 through 8, including values Fastify coerces from
scalar JSON or single-item arrays, and defaults to two workers when the field
is absent. The focused TypeScript probe exercised the HTTP validation envelope,
owner denial, and a persisted run in `01a259ca-ca19-745c-87ef-beac94568c76`.
The 11 TypeScript plan route and restart tests passed in
`01a259c8-cf74-7d8a-99a1-24b9f04eb1e5`. All 11 Rust composed plan and meeting
cases passed in `01a259c8-af0f-7724-944a-98f994e3a49f` before the combined
command timed out waiting for the Rust build queue for its next check.
Formatting and strict Clippy passed for the same Rust patch in
`01a259d7-29b2-7995-9d41-44c96912f70d`.

The [TypeScript DAG validator](../packages/gateway/src/services/orchestration/dag.ts)
requires at least one verification gate per task and reads the check from the
nested `check` object. The [TypeScript command verifier](../packages/gateway/src/services/orchestration/command-verifier.ts)
uses the consent-aware terminal executor in an owned gateway-local repository or
an isolated task workspace. The [Rust plan parser](../packages/gateway-rust/src/services/plan_runs.rs)
accepts missing gates and previously accepted only a legacy flat command shape. The guarded
[worker increment](../packages/gateway-rust/src/services/plan_worker.rs) routes
these commands through the shared consent executor and rechecks the admitted
attempt and its owned repository after approval. The composed regression passed
on archived `199d9721` with the guarded worker patch applied and its source
hashes recorded (`01a25a10-2133-70f9-bee0-8e8a41abbd98`). The six committed
files in `28d3b981` match that snapshot byte for byte. The regression verifies
that the command waits for approval, another user receives a denial, and the approved
command writes in the registered repository. `01931863` adds the TypeScript
nested command shape and the `gateId`, `required`, `passed` and `detail`
fields to its recorded outcome. Stored flat command gates retain their default
timeout and result shape. The composed binary test in
`01a25a2d-650a-7086-9f9a-aa84b7e387d7` passed on archived `6dccf2bc` with the
three files from `01931863` copied and compared. The legacy command still
waits for owner approval and writes inside the registered repository. A rejected
optional nested command records a failed gate, writes no file and leaves the
task passed. The full composed plan and meeting suite passed all 11 cases
serially on that snapshot (`01a25a35-cc31-7d91-ab15-ac538eb59ff4`). Two cases
timed out at account registration in the parallel run
(`01a25a30-4724-7b1c-a033-45208e60e5f6`).

Drafting a plan validates dependency order, authored resource claims, worker
and tool choices, and verification checks. It saves the draft to an owned
repository with every task proposed and publishes the Plan view event to that
owner. Draft validation rejects NUL bytes in command gates, consistent with the
native process admission check. The draft keeps the authored worker and gate
fields for the owner to review. Executor support for those fields is tracked
separately.
[TypeScript draft contract](../packages/gateway/src/tools/plan-tools.test.ts) ·
[Native run parser](../packages/gateway-rust/src/services/plan_runs.rs) ·
[Rust composed fixture](../packages/gateway-rust/tests/binary_plans_routes.rs).

The native text worker retains the task's explicit Jait backend and model in
its durable run definition. A check-only task runs its gates under the same
attempt admission and cancellation controls. JSON gates validate bounded files
against the workflow schema from the owned repository. The native gate uses
scoped file handles on Linux and Windows, so the file must meet the existing
regular, single-link file checks at open time. Command gates keep their separate
consent step. The composed fixtures cover an explicit model override and
check-only artifact and JSON gates in a gateway with no model credentials.
[TypeScript worker selection](../packages/gateway/src/services/orchestration/in-process-agent.ts) ·
[TypeScript check-only worker](../packages/gateway/src/services/orchestration/orchestrator.ts) ·
[TypeScript file verifier](../packages/gateway/src/services/orchestration/artifact-verifier.ts) ·
[Rust scoped files](../packages/gateway-rust/src/security/scoped_file.rs) ·
[Rust composed fixtures](../packages/gateway-rust/tests/binary_plans_routes.rs).

Plan apply and cleanup share the owner, local checkout, and finished-run checks
across HTTP and chat tools. The web Plan panel reads the worktree paths in
`cleanup.kept` after apply and `kept` after cleanup. Rust returns these lists and
the updated target commit as `head`. Cleanup confines removal to the run's
managed worktrees and uses Git's non-forced branch deletion. Git can retain a
branch whose configured upstream still needs its commits. The composed fixture
covers dirty worktrees, an existing merge, a foreign owner, and deletion of a
task branch only after the review branch contains it.
[Plan panel caller](../apps/web/src/components/automation/PlanRunPanel.tsx) ·
[TypeScript apply and cleanup](../packages/gateway/src/services/orchestration/workspace.ts) ·
[Rust composed fixture](../packages/gateway-rust/tests/binary_plans_routes.rs).

The [reference verifier dispatcher](../packages/gateway/src/services/orchestration/command-verifier.ts)
routes command, file and review checks separately. The
[file verifier](../packages/gateway/src/services/orchestration/artifact-verifier.ts)
checks the owned repository or task workspace. It checks metadata for artifact
gates and reads up to 4 MiB for content and JSON gates. The
[JSON schema subset](../packages/gateway/src/services/orchestration/json-schema-lite.ts)
bounds schema depth and validation errors. The
[review verifier](../packages/gateway/src/services/orchestration/review-verifier.ts)
uses the consent-aware in-process worker with read-only tools. Rust `bcff61bc`
checks artifact existence in the admitted attempt's owned, gateway-local
repository. The composed regression confirms that an approved command's output
satisfies the gate, that traversal is rejected at plan admission, and that a
symlink outside the repository fails the check. Formatting and the regression
passed on archived `9429159b` with the three artifact files
(`01a25a3f-a01c-706d-a318-0c05e4d70afc`). The staged and working files matched
that snapshot before commit (`01a25a41-e87d-7803-88d5-077ee8220117`). Content,
JSON and review checks, isolated workspaces, ACP and saved-agent execution
remain open. The
[reference ACP worker](../packages/gateway/src/services/orchestration/acp-worker.ts)
requires an owner-scoped provider in supervised mode and an isolated write
worktree, with per-call consent.

The [TypeScript consent access check](../packages/gateway/src/security/control-access.ts)
resolves workflow session ownership from the run for consent decisions. This
keeps the normal session authority for chats, terminals and WebSockets.
[Rust's HTTP consent listing](../packages/gateway-rust/src/runtime/consent_mount.rs)
and [SQLite decision lease](../packages/gateway-rust/src/security/control_access.rs)
resolve the workflow owner for consent reads and decisions, including mobile
decisions. Stored chat sessions retain their session ownership checks. The
reference checks owner-only read and approval in the
[workflow consent route suite](../packages/gateway/src/routes/consent-workflow.test.ts).
The archived runs `01a259ef-d4b6-749b-a292-b65e9d801d0a` and
`01a259f6-3a22-7fb2-b824-c92dff29a74a` passed on the unpatched `fd0f282f` base.
Comparisons of each patched path against the base identified that the archived
source copies omitted both patches (`01a25a0f-1be5-76b7-ba0a-8883b3979909`).
The working-tree consent run stopped at `rusqlite` 0.43 migration compile errors
(`01a259e9-c7b0-737e-81cf-e6f87d2e2033`). Verification of the workflow changes
requires a build from a snapshot containing the actual changes.
The [reference event and attention callbacks](../packages/gateway/src/index.ts#L686)
attach the originating chat to required approvals and link workflow attention to
that chat. The [web approval reducer](../apps/web/src/lib/pending-approvals.ts)
uses `originSessionId` on required events and removes a resolved approval by
`requestId`. It currently uses `sessionId` for reconnect snapshots. The Rust
socket patch carries the workflow session on consent events, checks workflow
ownership for live and reconnect delivery, and includes the origin only when
the workflow owner also owns that chat. The reference resolved broadcast uses
an empty session envelope. The Rust patch scopes resolution to the owner.
The HTTP origin-listing regression passed on archived `51640ab1` with the
exact two files committed in `0a298fc1` (`01a25a12-cabc-70e0-bc81-27497721eef3`).
It checks that the owner sees the pending request in the origin, that another
chat does not see it, and that another user cannot read or approve it. The
three focused owner-scope regressions passed on archived `6dccf2bc` with the
six Rust source files subsequently committed in `caf0f9f9`
(`01a25a2f-297c-7e96-b1d9-15866330d338`). They cover HTTP listing and decisions,
WebSocket delivery and reconnect snapshots for the workflow owner, and attention
links and individual approval actions in the originating chat. A hash comparison
against the staged files confirmed that the commit contains the tested workflow
changes (`01a25a36-57d8-7fc0-8800-03fa590f26a7`).

All 14 reference plan route, restart and workflow consent tests passed with the
API inventory freshness check in `01a259d9-d6b6-7702-93d5-1de8d79e76a3`.
All 19 TypeScript command and artifact verifier cases passed on archived
`fd0f282f` in `01a259f7-2796-7f47-a845-285b161199b0`. The first archive run
needed the installed workspace dependency links to load the command suite.

Commit `732f5ead` extends the composed plan regression to kill the gateway
while a provider request is in flight. It verifies the interrupted run and
attempt, foreign-owner denial, refusal to resume without an explicit decision,
and successful retry under a distinct attempt ID. Formatting and the focused
composed test passed on frozen `f91b0c39` with the exact test patch
(`01a25db8-fab9-79a4-92af-279ee92bae49`). The independent commit candidate
matched all 827 recorded inputs (`01a25dca-0712-75be-8c59-d621532dfe8e`).
[Composed plan test](../packages/gateway-rust/tests/binary_plans_routes.rs).

## Floor plan agent tools

The standalone gateway mounts the Floor plan HTTP routes and their pipeline
service. The four agent tools are still absent from the composed registry.
`floorplan.scan` writes the scan cache and returns `projectRoot`, `status`, and
`output`. `floorplan.build` generates the map, returns the same fields, and
sends `floorplan.update` to the originating chat after a successful build.
`floorplan.status` returns `projectRoot` and `status`. `floorplan.query` returns
`projectRoot` and the bounded lookup output in its `message`.
[TypeScript tool definitions](../packages/gateway/src/tools/floorplan-tools.ts) ·
[Native pipeline](../packages/gateway-rust/src/services/floorplan.rs) ·
[Native HTTP routes](../packages/gateway-rust/src/routes/floorplan.rs).

The authenticated direct execution route returns the result fields at the top
level. The registry inserts page links in `data` separately. Chat tool events
and model history serialize `ok`, `message`, and `data`. A port needs both
projections to reproduce the direct response without changing the model's
context. Direct and chat fixtures should also check that the execution still
belongs to the current project after approval.
[Direct tool route](../packages/gateway/src/routes/terminals.ts#L516) ·
[TypeScript registry](../packages/gateway/src/tools/registry.ts#L545) ·
[Model result serializer](../packages/gateway/src/tools/model-result.ts#L66) ·
[Native registry bridge](../packages/gateway-rust/src/runtime/chat_tools.rs).

The TypeScript query service launches the generated command in the map directory.
The Rust map lookup uses the bundled query code with `graph.json` opened through
a file handle scoped to the selected root. The generated viewer command reads
its adjacent graph. A differential run matched overview, find, show, path and
unknown-item output (`01a27a5c-648e-755a-a999-9d2c173c6a88`). Rust exposes
`floorplan.query` and `floorplan.status` through the interactive tool
dispatcher. An explicit `projectRoot` must resolve to the chat's authorized
local root. Status opens the scan, architecture, graph, and index beneath
that root. The direct responses include `projectRoot` and status returns the
same map metadata as the HTTP status route. Model results carry the message.
The binary fixture exercises both tools and denial of a root outside the
chat's scope. Scan and build still need scoped inputs and outputs. All four
tools remain pending in the governed ledger.
[Reference query service](../packages/gateway/src/services/floorplan.ts#L358) ·
[Native map service](../packages/gateway-rust/src/services/floorplan.rs) ·
[Graph lookup code](../packages/gateway/skills/floorplan/assets/graph-query.js).

### Track 7 vendored skill files

Keep the Floorplan and Dependency Review directories in full under
`packages/gateway/skills` for source-backed gateway installs. The Rust skill
registry discovers both directories and the gateway's Floorplan service
invokes the shared Node scan and build scripts. Keep the helper modules,
viewer assets, and stand-alone commands with the skills so their relative
imports and generated files continue to work. Any standalone Rust package
that offers these skills must ship those directories and a Node runtime.
[Skill discovery](../packages/gateway-rust/src/runtime/skills_mount.rs) ·
[Floorplan service](../packages/gateway-rust/src/services/floorplan.rs) ·
[Floorplan skill](../packages/gateway/skills/floorplan/SKILL.md) ·
[Dependency Review skill](../packages/gateway/skills/dependency-review/SKILL.md).

The Rust query service embeds `graph-query.js` and `query-cli.mjs`. The Node
builder also uses these files to generate a standalone query command, copies
the viewer server and page policy helper, and embeds the UI and layout assets.
Dependency Review continues to run its Node script when invoked by the skill.
These dispositions award no native coverage credit.

Offline verification checked the syntax of all 37 tracked Floorplan JavaScript
files and the dependency scanner. A disposable Floorplan project produced the
map, graph, query command, and viewer server. A disposable Git project with one
declared dependency produced the expected JSON and Markdown inventory with
registry signals and OSV lookup disabled. A copied Floorplan bundle produced
identical output and exit status for six queries through the generated CLI
and the stdin invocation used by Rust. An offline gateway package contained
both complete skill directories. Its extracted Floorplan build generated a
runnable query command, and Dependency Review generated both local reports.
The ledger records the live fingerprints and package check. A standalone Rust
distribution still needs its own packaging verification.

## Preview tools

The TypeScript registry exposes `browser.close`, `browser.restart`, and
`browser.logs` for discovery. The older `preview.*` calls are compatibility
entries. Rust mounts these names on the owner-checked Preview service. The
`browser.inspect` compatibility call uses the same handler and navigation
permission checks as `browser.open`. Starting or restarting a project command
passes through the launch authority for the
selected root, command, and loopback target. Browser data requires a continuous
sharing grant. The tool updates the owner's session panel state for reconnect.
The standalone fixture covers lookup, launch approval, panel replay, sharing,
logs, and close.
[TypeScript registry](../packages/gateway/src/tools/index.ts#L736) ·
[Preview tool adapter](../packages/gateway-rust/src/runtime/preview_chat.rs) ·
[Standalone fixture](../packages/gateway-rust/tests/binary_tool_policy.rs).

## Preview subscription replay

The reference sends the current preview to a newly subscribed chat socket after
`ui.full-state`. Rust reuses the owner-scoped HTTP preview read and queues the
same `preview.session` payload on the bound socket. Delivery rechecks the
subscription and session ownership. The composed binary test disconnects after
navigation and verifies that the owner receives the current snapshot on reconnect
and a second user is denied.
[Reference subscription callback](../packages/gateway/src/index.ts#L1532) ·
[Composed preview test](../packages/gateway-rust/tests/binary_coverage_100_batch3.rs).

### Managed preview verification on 2026-12-15

The Unix listener used by the managed preview adds a 36-byte relay suffix to the
fixture database directory. The first run used a nested disposable directory
and exceeded the path length accepted by the listener. Both the managed live
view and owner-scoped read tests passed with the standard disposable root on the
same compiled tree, `490bc599fd5db57c19ad3a024c79735432896196`.
The failed execution was `01a279e4-b740-76c7-8276-7c4cb333ed14` and the passing
execution was `01a27a2b-12ad-7536-a9f6-bb6e2e08f3b1`.
[Relay path construction](../packages/gateway-rust/src/runtime/preview_origin_relay.rs) ·
[Composed preview fixture](../packages/gateway-rust/tests/binary_session_routes.rs).

## Managed preview screenshots

The standalone gateway returns `{screenshot: string | null}` from the owned
managed browser. The screenshot uses the
current preview generation's attached Chromium pipe. Capture is confined to the
approved origin and tied to the main frame and document loader. The actor checks
the owned local session and secret-safe state before and after the request. The
route returns `{screenshot: null, suppressed: true}` in secret-safe mode. An
HTTP-only snapshot returns `null`. The configured legacy
CDP endpoint grants no screenshot authority. Responses retain the route's 2 MiB
JSON cap, and the capture-specific CDP reply cap is 4 MiB. Agent-owned browser
capture remains open.
[TypeScript screenshot service](../packages/gateway/src/services/preview.ts#L649) ·
[Native Chromium pipe](../packages/gateway-rust/src/runtime/preview_docker.rs).

All seven focused composed Rust tests, formatting and strict Clippy for the
library and both integration targets passed on the source committed as `becab49a`
(executions `01a255e6-90df-734a-b4fc-72435200bb27` and
`01a255eb-e124-79c5-98a2-5d220054784f`). The composed fixture verified a PNG
larger than the ordinary CDP frame limit, owner denial and secret-safe mode both
before capture and when enabled during capture. A separate real Chromium pipe
probe rendered a synthetic, loopback-only page to PNG and verified that the
main frame and document loader stayed stable (`01a255eb-98e1-7fd8-8f8b-e7e9f0cdf115`).

## Managed preview inspection

The owned managed Chromium preview now supplies the reference inspection fields,
including the DOM snapshot, optional selector diagnosis, and base64 screenshot.
It uses a fixed script in an isolated world on the main frame and passes the
selector as an argument. The confined browser lease checks the admitted origin,
frame and document loader. The gateway rechecks the owner, current generation,
and secret-safe state before returning capture data. The bounded collector
uses main-frame CSS selectors and omits form control values. The HTTP-only preview
returns the reference inspection envelope with nullable `page`, `snapshot`,
`target`, and `screenshot` fields. It also retains the parsed `title`,
`statusCode`, `selector`, `text`, `elements`, and `capturedAt` fields. The
project panel reads the shared inspection envelope for both preview modes.
[TypeScript inspection service](../packages/gateway/src/services/preview.ts#L673) ·
[Project panel inspection reader](../apps/web/src/components/project/project-panel.tsx#L1756) ·
[Web client secret-safe state](../apps/web/src/components/chat/dev-preview-panel.tsx#L408) ·
[Composed managed preview test](../packages/gateway-rust/tests/binary_session_routes.rs) ·
[Batch 3 fallback test](../packages/gateway-rust/tests/binary_coverage_100_batch3.rs).

The eight inspection files committed in `a5ab0c18` match the frozen source used
for seven passing composed tests and scoped strict Clippy
(`01a255f9-6f00-781f-9cb8-98e9c983738c`). The test fixture independently verifies
the sampled metrics URL and the URL reported by the committed frame, selector
results, owner denial, and suppression when secret-safe mode activates during
inspection. A real Chromium probe verified fragment URL handling, focus,
dialogs, selector diagnosis, and omission of password values
(`01a255f5-01e4-7694-9a80-a7f90d874923`). The 24 focused reference tests passed
(`01a255f5-9ce1-7195-9e61-7a6c4cace501`), and the committed inventory is current
(`01a255fd-2467-7002-bc0c-4ce7479e726e`).

The HTTP-only fallback and its Batch 3 test committed in `e402576e` match the
frozen candidate from the four passing composed tests and scoped strict Clippy
(`01a255ff-ed9d-762d-b61e-fd7ce44f7bc9`).

## Managed preview browser events

The TypeScript browser surface collects console messages, page errors, request
failures and HTTP responses. The project panel reads those events from
`browserEvents` on the preview session. The Rust managed lease captures all
four event types from the attached page and retains the most recent 200 events.
Session reads, inspection, and the owner WebSocket use the same retained events.
The console pauses on a burst and emits a notice when capture resumes.

The Rust preview has a single approved origin and rejects cross-origin
navigation. Its event capture follows that boundary and omits request metadata
for other origins, credential-bearing URLs, and other Chromium attachments.
Console and page errors require a live default execution context with the
approved origin. Capture begins after `Runtime.enable` replies so startup replay
cannot expose console history. Text and context counts are bounded. The current
lease and secret-safe checks apply before retention and publication.
The HTTP-only preview has no Chromium attachment and returns an empty event
list. The composed managed preview fixture covers owner delivery, a foreign
attachment, a foreign origin, and secret-safe suppression
(`01a25670-fae8-79bd-b778-207e6193b385`). A focused check of the collector
covers redirects, buffer eviction and revocation (`01a25672-2f09-7575-8d67-1136d6a78a5a`).
The three composed preview tests verify the subsequent console and page-error
capture (`01a25678-0d5c-7333-80bc-15f278a6ac26`). A focused check also covers
startup replay, execution context destruction, and console flood pause and
resume (`01a25678-a0a5-787a-9a14-9249c0738c58`).
[TypeScript event producer](../packages/gateway/src/surfaces/playwright-node-bridge.cjs#L410) ·
[TypeScript preview session](../packages/gateway/src/services/preview.ts#L623) ·
[Project panel event filters](../apps/web/src/components/project/project-panel.tsx#L1630).

The owned Chromium lease drains unsolicited pipe frames between requests and
preserves partial frames when a command takes over. The composed fixture sends
more traffic than the pipe can buffer before a socket subscribes. It completes
a partial frame after the next command starts. The five files committed in
`113cbf4b` match the frozen source used for the passing composed preview tests
and scoped strict Clippy (`01a2560b-04c7-7174-8d18-296648492816`).

The lease also drains oversized unsolicited frames through the next CDP frame
delimiter with bounded memory. Command responses retain their existing caps
and validation. Three composed preview tests and scoped strict Clippy passed
on the source committed as `2f16e25d`. The fixture sends a partial 1 MiB idle
frame and completes it after the next command starts
(`01a2561b-6c18-7cd7-8397-7413c753d15b`).

## Preview browser URL refresh

`PreviewService.refreshBrowserUrls` samples the live browser for a ready preview
when an authorized socket is subscribed to that chat. The reference's scheduler
runs every three seconds, avoids overlapping passes, and limits each metrics
request to 2.5 seconds. It publishes `preview.session` when `metrics.url` changes.
The web client's address bar and chat browser view use `metrics.url` to follow
navigation performed inside the browser, including history and redirects.
[Reference scheduler](../packages/gateway/src/index.ts#L350) ·
[Reference service](../packages/gateway/src/services/preview.ts#L602) ·
[Address bar consumer](../apps/web/src/components/remote/browser-address-bar.tsx#L80).

The standalone preview mount samples each ready managed browser through its
own attached CDP pipe. The three-second interval permits one in-flight sample
per generation, with a 2.5-second sample deadline. The gateway checks for the
owner's live chat subscription before sampling and again before publication.
It checks that the origin and browser lease are still current, then publishes
URL, title and sample time through the existing `preview.session` event only
when the URL changes. A sample requires one page target with either
`about:blank` or an HTTP(S) URL without credentials. Ambiguous targets and
browser-internal URLs retain the previous metrics. Managed sampling leaves the
legacy HTTP snapshot and global CDP paths untouched.
[Rust preview mount](../packages/gateway-rust/src/runtime/preview_mount.rs) ·
[Private browser pipe](../packages/gateway-rust/src/runtime/preview_docker.rs) ·
[Owner subscription](../packages/gateway-rust/src/ws.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_session_routes.rs).

The API inventory maps this refresh to the Rust preview mount and the composed
managed-view test. That test confirms that unbound and foreign sockets do not
trigger sampling, then observes the updated URL on the owner's socket. Both
inventory freshness checks and all 94 inventory tooling tests passed on the
mapping candidate (`01a2561d-c30e-79ff-b702-3cfca81fdc8f`).

The managed browser starts with a blank app window. After verifying the running
container's isolation, the gateway sends the current generation's admitted URL
through the private pipe. It waits for the main document's `DOMContentLoaded`
event for that navigation before publishing the viewer. Startup samples the
initial URL and title when available. Navigation failure prevents the viewer
from being published and triggers cleanup of the browser and origin. The
binary fixture checks startup navigation and later page transitions through a
fake Docker engine. A standalone Rust run with the real `recovery-v3` image
loaded the admitted path and query before readiness, returned a rendered frame
through the signed RFB WebSocket, and accepted stop (execution
`01a2556a-87c8-7085-a74d-421467e9dd55`). Cleanup confirmed removal of the test
preview containers and temporary image alias (execution
`01a2556b-1688-7ec2-8dd0-b403e8a01df8`). All three composed Rust preview
regressions passed on the startup snapshot (execution
`01a25588-3d2d-737d-8f69-80c99f4b17a0`). The isolated-lease unit run timed
out while compiling under the terminal memory limit (execution
`01a25575-2e45-70b0-b660-f851e3ae0c7b`). A separate watcher also timed out
while waiting for the original compiler (execution
`01a2558a-76c0-70b2-be84-3adddd5f38d3`). All five original isolated-lease
unit cases passed in a focused harness that compiled the frozen sandbox modules
and linked the existing gateway library (`01a255d8-da76-79e3-891a-dde8637ffc8f`).
The full gateway unit build remains pending. Startup landed in `fe0fd949`.
Optional performance metrics remain open.
[Isolated entrypoint](../packages/gateway-rust/src/security/sandbox_managed_preview.sh) ·
[Reference browser metrics](../packages/gateway/src/surfaces/browser.ts).

The earlier loopback-port preview lease creates the sandbox with Docker before
starting it. It uses the prepared native browser image and asks the local engine to allocate
IPv4 loopback noVNC, VNC, and CDP ports. The reference container live-view path
also disables the project mount and returns these three ports. The native lease
validates the reported bindings before probing readiness. A failed create
can reclaim an observed container only when its attempt label matches. A
cancelled waiter leaves teardown to the supervisor, which removes the full
container ID. The Unix executable adapter pins the Docker path and socket and
starts children with an empty environment and a private working and config
directory. It bounds subprocess output and lifetime and can drain teardown
submitted during launch. Reconciliation of stopped containers that appear after
failed-create inspection remains open.
[Reference live-view launcher](../packages/gateway/src/services/live-view-manager.ts#L74) ·
[Native preview lease](../packages/gateway-rust/src/security/sandbox_manager_preview.rs) ·
[Unix Docker adapter](../packages/gateway-rust/src/runtime/preview_docker.rs) ·
[Engine fixture](../packages/gateway-rust/src/security/sandbox_manager_browser_tests.rs).

The lease retains the session authority and checks it again before handing a
new browser back to the caller. Readiness uses fixed paths on the verified
loopback ports. CDP discovery checks the running container's identity and port
bindings, then requests `/json/list` with a 2.5-second limit, a 64 KiB response
cap and no redirects or proxy. A single page with a valid ID is required. The
lease derives the socket URL from that ID and its CDP port, then rechecks the
bindings and session authority before returning it. Fixtures exercise malformed
and ambiguous replies, redirects, ownership loss and a stopped lease. Live
browser attachment and URL refresh still require session composition.
[Typed discovery](../packages/gateway-rust/src/security/sandbox_manager_preview_cdp.rs) ·
[Lease authority](../packages/gateway-rust/src/security/sandbox_manager_preview.rs).

The lease can sample the discovered page address without executing page code or
using the advertised socket URL. A sample is limited to 2.5 seconds, including
checks of current session authority and the running container's port bindings
around the request. It rejects a target from a different lease or a replacement
page. Only HTTP(S) addresses without user information and `about:blank` can be
published. File paths and inline or browser-internal content leave the last
published address intact. The reference navigation handler already requires
credential-free HTTP(S) for address-bar requests. The Rust sampling filter
applies the same rule to browser-originated addresses before they can reach chat.
[Read-only sample](../packages/gateway-rust/src/security/sandbox_manager_preview.rs) ·
[Reference navigation](../packages/gateway/src/services/preview.ts#L528).

The lease can also hand the runtime a read-only sampling handle before it
releases the preview owner lock. The handle binds the same page and Docker
container without retaining the container. Explicit stop revokes all copies
before waiting for Docker, and dropping the lease revokes them before
scheduling cleanup. The lease fixture checks an in-flight read while removal
is pending and confirms further reads issue no Docker calls. Applying a sample
still requires a current ready preview generation and live chat authority.
[Sampler and teardown](../packages/gateway-rust/src/security/sandbox_manager_preview.rs) ·
[Lease fixture](../packages/gateway-rust/src/security/sandbox_manager_browser_tests.rs).

The Rust browser lease can ask the shared database worker to recheck its bound
owner and active local chat with a bounded lookup. The check shares the
session and node rules used for local preview process launch. It rejects
paired-node selection and denies reads after archival, reassignment, deletion,
or database shutdown. The standalone preview mount binds this authority to
the current generation and checks it before and after startup navigation.
[Local preview authority](../packages/gateway-rust/src/runtime/preview_authority.rs) ·
[Generation authority](../packages/gateway-rust/src/runtime/preview_managed.rs) ·
[Reference route ownership](../packages/gateway/src/routes/preview.ts).

Managed preview navigation in the reference checks the initial local or private
host. Navigation in agent-owned previews uses the existing surface and its
normal URL bar behavior. The reference container launcher enables network
access and a host gateway. The Rust HTTP snapshot client disables redirects,
but Chromium would make its own requests for redirects and subresources. Loopback
publication limits incoming connections to the container's control ports. A new
managed browser also needs an egress boundary that applies independently of the
browser process before navigation, with a way to reach the authorized preview
origin. Agent-owned previews require proof that the existing surface belongs to
the authenticated session. URL sampling can use that surface only once ownership
and the current preview generation are bound in the runtime.
[Reference live-view launcher](../packages/gateway/src/services/live-view-manager.ts#L74) ·
[Native HTTP snapshot transport](../packages/gateway-rust/src/runtime/preview_mount.rs#L404).

TypeScript browser tools select the visible browser by its surface ID and chat
session before attaching it to a preview. Restart keeps that surface ID and the
sharing choice, and idle relinking respects an active user takeover. The Rust
surface registry is mounted for terminal lifecycle events and accepts browser
factories. The standalone runtime has no registered browser driver. The Rust
reopen route currently publishes an HTTP snapshot. Its optional configured
DevTools target and live-view port are process-level settings and do not establish
ownership of a live browser surface. Session-bound driver startup, restart,
sharing and relinking still need composed evidence.
[Reference browser selection](../packages/gateway/src/tools/browser-tools.ts#L187) ·
[Reference preview lifecycle](../packages/gateway/src/services/preview.ts#L337) ·
[Native driver interface](../packages/gateway-rust/src/surfaces/browser.rs) ·
[Standalone composition](../packages/gateway-rust/src/runtime/application.rs) ·
[Native reopen route implementation](../packages/gateway-rust/src/runtime/preview_mount.rs).

The snapshot handoff increment (`b16248e7`) starts a reopened snapshot under user
control and keeps the browser ID and viewer across sharing changes. Repeating
the same choice leaves the timestamp and grant valid. Sharing with the agent
rejects new DevTools grants with `409`, invalidates issued grants, and closes
idle DevTools WebSockets. Taking control again requires a fresh grant. Four
composed Batch 3 tests covered the handoff and existing preview routes. Three
managed preview regressions, formatting, and strict Clippy for the library and
both integration test targets passed on the same frozen Rust source
(`01a255c9-a6c7-79fe-b225-a9ade8c6b3a3`). All 22 reference preview service and
DevTools route tests passed (`01a255ca-0296-7b4c-9510-94752cb6e9da`).
The configured DevTools bridge still serves the snapshot compatibility path.
Agent-owned driver startup and command dispatch need separate runtime wiring.
[Reference preview control](../packages/gateway/src/services/preview.ts#L473) ·
[Reference DevTools transport](../packages/gateway/src/routes/browser-devtools.ts#L111) ·
[Composed DevTools test](../packages/gateway-rust/tests/binary_coverage_100_batch3.rs).

Concurrent restarts of the same owned preview share one consent request and one
replacement generation. The last waiting request cancels an unfinished restart
when it disconnects. Owner stop or an explicit replacement also cancels it.
The composed tests exercised overlapping restart requests for both managed
Chromium and process-only previews. All three preview regressions, formatting
and scoped strict Clippy passed (`01a255d4-a6bb-75fa-991b-d7be502332f7`). An owner
stop also cancels pending snapshot reopens. Four composed Batch 3 tests covered
the upstream connection closing, foreign owner denial and a successful fresh
reopen (`01a255b9-bdbb-78d9-b5fa-9820aeff59d8`). These changes landed in
`4f34e224` and `512de0ea`, respectively.
[Reference restart](../packages/gateway/src/services/preview.ts#L337) ·
[Composed preview lifecycle](../packages/gateway-rust/tests/binary_session_routes.rs).

The Unix socket relay shares the local launch URL policy and forwards to one
numeric loopback socket selected by the gateway. It checks the current preview
authority before creating the socket, before and after each upstream connection,
and periodically while streams are open. Revocation or relay shutdown closes
the listener and its streams.

The relay requires HTTP/1.1 origin-form requests and a single `Host` matching the
approved origin. It parses and re-encodes requests, removes hop-by-hop headers,
and closes ordinary connections after one request. It forwards WebSocket traffic
for HMR only after validating both sides of the upgrade. Regression fixtures
cover body and query preservation, network-free rejection of mismatched or
ambiguous authority, a failed upgrade, and revocation of a live HMR tunnel.
TypeScript managed navigation also admits private-network destinations. The
isolated relay currently admits a single HTTP loopback origin. Startup and
same-origin navigation, reload and history use the private control pipe and
recheck the current lease. The composed history test covers a cancelled
request during a partial CDP frame and verifies controls recover on the same
viewer (`01a255ab-e7f0-7254-9e73-b45d27e5d439`). The controls landed in
`826b4977`, `0843e1d1` and `12c0b925`. Isolated HTTPS transport remains open.
The HTTP snapshot path keeps its original endpoint lookup and TLS verification.
The preview host exposes the probe's connected peer only when it matches the
exact launch address list and
the requested generation is still ready with an active process and unexpired
grant. A missing or unapproved peer yields no relay destination.
[HTTP authority policy](../packages/gateway-rust/src/runtime/preview_origin_http.rs) ·
[TypeScript managed navigation](../packages/gateway/src/services/preview.ts) ·
[Jait web HMR configuration](../apps/web/vite.config.ts) ·
[Readiness peer](../packages/gateway-rust/src/services/preview_process.rs) ·
[Generation checks](../packages/gateway-rust/src/services/preview_host.rs) ·
[Local origin relay and tests](../packages/gateway-rust/src/runtime/preview_origin_relay.rs) ·
[Local launch policy](../packages/gateway-rust/src/runtime/preview_authority.rs).

The isolated browser entrypoint runs as a nonroot user with only loopback
networking and a read-only mount of the relay socket. It binds a loopback shim
at the approved browser origin, starts Chromium with CDP on inherited pipes,
and serves RFB on a private Unix socket. It disables both IPv4 and IPv6 RFB TCP
listeners and restarts x11vnc on failure. A synthetic Docker run using the
reference's `stagehand-v4` image exercised HTTP and HMR through the relay, IPv4
and IPv6 listener scope, RFB reconnect and recovery, and exact-container cleanup
before and after startup. The browser lease now binds RFB access to the
verified container and the current preview generation. The standalone preview runtime
retains that lease and uses the attached pipe for URL sampling.
[Isolated browser entrypoint](../packages/gateway-rust/src/security/sandbox_managed_preview.sh) ·
[Reference browser image](../packages/gateway/src/security/sandbox-manager.ts).

The local Docker adapter can start a container over non-TTY stdio using only a
full container ID. It uses the pinned executable and local socket, discards
stderr, and supervises the attached client through teardown. The CDP readiness
probe checks the matching `Browser.getVersion` reply and closes the connection
on cancellation, timeout, or invalid framing. A fake engine exercised fragmented
frames, interleaved events, oversized and truncated replies, and client reaping.
An isolated Chromium container returned two version replies through this
adapter. The isolated launcher verifies metadata before startup and after CDP
readiness. The managed lease stops the browser when the preview origin loses
authority.

Private RFB uses a fixed non-TTY Docker exec command directed at the Unix socket
inside the verified container. The gateway checks current authority before and
after opening the stream, bounds connection count and greeting time, and reaps
the Docker client on disconnect or lease closure. The isolated Chromium fixture
exchanged the RFB greeting and security types, then observed EOF and exact-ID
container removal after the owning chat was archived. The fixture used the
cached `stagehand-v4` image.

The existing live-view WebSocket routes resolve either an owner-registered
loopback port or an owner-registered private RFB capability. Managed leases
reserve a decimal handle outside the TCP port range. The web client treats the
ID as part of the path, so the noVNC URL and the `live:<id>` token scope keep
their existing shapes. A managed handle resolves only to the same lease and
cannot resolve to the loopback proxy. Managed upgrades relay binary frames,
reuse gateway origin and connection limits, and close when the browser lease
or WebSocket transport shuts down. Focus and live-view grant requests use the
same registry. The noVNC viewer grant rewrites the selected socket path in a
same-origin viewer URL, preserving query and fragment settings for both viewer
variants. Focused fixtures cover owner isolation, expiration, legacy port
lookup, binary exchange, rejection of text frames and viewer URL rewriting.
[Web client path validation](../apps/web/src/components/chat/chat-browser-view.tsx) ·
[Live-view lookup](../packages/gateway-rust/src/routes/preview_proxy.rs) ·
[WebSocket relay](../packages/gateway-rust/src/runtime/ws_transport.rs).

On the standalone settings-backed application, configure absolute paths to the
trusted Docker CLI and local Unix socket with
`JAIT_RUST_PREVIEW_DOCKER_EXECUTABLE` and `JAIT_RUST_PREVIEW_DOCKER_SOCKET`.
The database parent must leave room for the relay's Unix socket path. Prepare
`jait/sandbox-browser:recovery-v3` on that engine before use. Without Docker
configuration, the existing Rust local preview path remains available.

The preview mount launches the isolated browser after the consented local HTTP
origin passes readiness. It publishes `remoteBrowser.novncUrl` and a numeric
`novncPort` handle that fits exactly in a JavaScript number. `vncPort` is `null`
because the raw RFB socket stays inside the container. The Browser view uses
the viewer URL and the existing signed grant. The gateway revokes the
lease on replacement, stop, archival and shutdown, and waits for pending
Docker cleanup during graceful shutdown. The binary fixture exercises the
signed RFB path and the lifecycle against a fake local engine. The standalone
Chromium run above confirms startup and rendered RFB output with `recovery-v3`.
[Preview mount](../packages/gateway-rust/src/runtime/preview_mount.rs) ·
[Browser session view](../apps/web/src/components/remote/no-vnc-session-view.tsx) ·
[Binary fixture](../packages/gateway-rust/tests/binary_session_routes.rs).

The local Docker adapter implements the separate typed browser image build
port for `recovery-v3`. It accepts only the embedded browser Dockerfile and
fixed tag, uses the pinned local socket and executable, and gives each build a
private empty context and a separate Docker config directory. The process pool
serializes builds and bounds client output and runtime. On caller cancellation,
the retained task reaps the Docker client before removing its workspace. The
fake engine checks the exact request, exit status, cancellation and subsequent
reuse. A standalone Docker build of the embedded browser image succeeded
(execution `01a25567-14d8-756f-84a5-8d0d349846fd`). Composition still needs to
supply an authorized build port.
[Local Docker adapter and tests](../packages/gateway-rust/src/runtime/preview_docker.rs) ·
[Isolated lease and RFB authority](../packages/gateway-rust/src/security/sandbox_manager_preview_isolated.rs) ·
[Generation-bound managed lease](../packages/gateway-rust/src/runtime/preview_managed.rs).

The Rust hub can check refresh admission for the preview owner and session. It
requires a live, authenticated user socket bound to that session, excludes
paired nodes, rejects deleted chats, and rechecks the same connection and
subscription generation after looking up chat access. TypeScript uses the
subscription to admit the refresh and publishes through its ordinary
session-authorized fan-out. The Rust preview publisher also reaches authorized
owner sockets on other chats.
[Reference admission](../packages/gateway/src/ws.ts#L1382) ·
[Reference refresh and publication](../packages/gateway/src/index.ts#L342) ·
[Native hub](../packages/gateway-rust/src/ws.rs) ·
[Native preview publisher](../packages/gateway-rust/src/runtime/preview_mount.rs#L616).

Before applying each sample, verify that the browser and preview still match the
generation sampled and the session remains accessible. Extend
the composed preview lifecycle test with a gateway-owned browser metrics fixture
that supplies the initial URL and changes it during a sampled navigation, without
calling `/api/preview/navigate`. Assert that the existing authenticated `subscribe`
flow receives one `preview.session` with the changed `session.metrics.url`. Assert
that the other signed-in user's socket receives no event, and that removing the
subscription stops further probes. Hold a sample across timeout and across preview
stop or replacement to verify that late results cannot update or restore a preview.
[Composed preview lifecycle test](../packages/gateway-rust/tests/binary_coverage_100_batch3.rs).

## In-place pilot decision

A Bun-only FFI pilot is not a viable shipped integration boundary: gateway
`start` uses Node, and `scripts/package-desktop.mjs` stages a target-OS Node
runtime and package files. A cross-runtime native addon remains technically
unproven here, including its ABI, artifacts and rollback on each supported
platform. Windows desktop and Linux build paths exist in release workflow; those
are not evidence that a new addon ships everywhere. Existing chat and approval
Playwright tests provide client coverage candidates, but have not tested such an
addon. Any effectful integration must retain the existing authenticated tool and
consent executor, cancellation and permission checks. Rollback would require a
verified previous package and explicit selection of its matching binary; it is
not established by merely falling back on load failure. No production hybrid
pilot is implemented: it would not establish the authorized standalone swap.
Revisit only if a narrowly scoped, cross-runtime, packaged experiment can be
shown without changing the replacement requirement.

## Hermes-inspired launch work

Ship these capabilities with the standalone Rust gateway and track their
acceptance checks independently of migration parity and cutover.

The repository Todo is the starting point for Kanban. It already has persisted
statuses, owner-scoped routes, completion history and a manual thread action.
A separate local board would duplicate task and access rules. An external board
would add an account and network dependency. Extend the existing local records
and use the thread and plan-run services for execution.

1. **Repository board.** `TodoPage.tsx` provides Open, In progress and Done,
   using `routes/repo_proposals.rs`. Existing Todo records appear without a
   schema migration or API change. `tests/e2e/todo-board.spec.ts` exercises both
   move controls, reload, reopening and completion history. Running a card is
   a manual action through the existing thread flow.
2. **Assignment, claims and review.** The Rust Todo routes persist the
   assignee, lease, attempt ID, execution link and review decision. Existing
   clients retain `open`, `in_progress` and `done`. Tickets show the saved agent's
   profile. The Agent work dialog handles handoff, claim and review, and a card
   links to its execution thread. SQLite checks covered concurrent claims,
   reclaim after reopening the database, stale attempts and repository ownership.
   Start supervised execution claims the ticket, creates a verified worktree,
   and links a delivery thread for the saved agent. A retry can reuse the same
   worktree and thread. Starting requires an active Jait agent and a registered
   local repository. Changing an assignment by itself never starts a run.
3. **Reviewable skill learning.** In a local project chat, `skills.propose`
   reads an existing project skill or stages a replacement with its base digest
   and source chat. The project owner can review, apply or reject the change in
   Settings → Skills → Proposals. Approval checks the current digest and replaces
   `SKILL.md` atomically. Stale proposals require a fresh read and proposal.
   An owner can opt in to background review under Jobs by creating a **System Job**
   with command `skills.review` and arguments
   `{"projectId":"<local-project-id>","skillId":"<existing-skill-id>","model":"<configured-jait-model>"}`.
   On the chosen schedule, the job sends the current skill and bounded excerpts
   from the latest completed project delivery thread to the specified model on
   the owner's configured Jait backend. It skips work already reviewed by the
   job and stages any changes for the same owner approval flow.
4. **Tool-heavy automation.** `file.batch` runs up to four project file
   operations in sequence with the originating session, normal permissions
   and per-step consent. It stops on the first failure or cancellation and
   preserves completed effects. Each result is bounded, and `statusOnly`
   omits data where only the outcome is needed. A general script runtime would
   need separately verified isolation and dispatch before it could use tools.
5. **Messaging, terminal UI and execution backends.** The terminal chat opened by `jait` creates or
   resumes an authenticated session and supports cancellation. Use
   `JAIT_ACCESS_TOKEN` for credentials and `--session <id>` to resume. The CLI
   points to the local gateway by default. It leaves approvals and questions to
   the session in Jait. Telegram, WhatsApp and Teams have native adapter code.
   Additional channel and cloud execution integrations need a specific service
   and accounts for end-to-end verification. Cloud execution also needs scoped
   credentials, bounded cancellation and cleanup before it can host project tools.
6. **Batch evaluations and trajectory export.** `jait-eval-replay` runs local
   deterministic fixtures with an optional versioned JSONL trace. The
   authenticated session export projects persisted activity to a bounded list
   of event categories scoped to the owning session and project. The isolated
   paid Rust evaluation transport remains open. See
   [Agent evaluations](agent-evaluations.md) for invocation and output details.

## Dependency waves and gates

1. **Evidence and inventory** — reconcile source drift and missing/new files;
   inventory HTTP, WebSocket, background services and all clients; review
   contracts and run the source-bound gate on a frozen snapshot. Open.
2. **Composed runtime and chat** — retain authenticated session ownership,
   durable replay and bounded cancellation; integrate selected configured
   providers and real consent-aware tools. Open. The web request currently sends
   `clientMessageId`, `provider` and often `model`; strict Rust request parsing
   rejects them. Node validates and persists the client ID and returns 409 for
   a duplicate; accepting it without atomic durable deduplication is unsafe.
3. **Remaining native surfaces** — mount and black-box test all routers and
   implement missing background and client surfaces, including ferridriver,
   messenger, teams, forge, preview, updates, Telegram and desktop host. Open.
4. **Replacement evidence** — client and browser smoke, ACP and OpenAI chat
   with tools and consent, differential contracts, recovery and platform tests,
   measured capacity and soak, bounded resources, rollback and activation.
   Full fmt, strict Clippy and tests must pass on the final snapshot. Open.

Next slice: trace client message ID storage and duplicate handling across the
composed route, session lease and durable database; implement the atomic contract
with focused authenticated HTTP and client/differential tests before provider
selection. Preserve unrelated working changes and do not award verified credit.

## Chat history slice — 2026-11-13

The authenticated message projection now returns Node-compatible
`clientMessageId` for existing user rows whose persisted ID starts with `user-`,
while retaining the indexed display ID. This is a history-read slice, not new
turn admission or duplicate prevention. Focused projection coverage checks
pagination, other roles, ordinary IDs and owner isolation. The route still
rejects new `clientMessageId` requests: the native event log and materialized
rows need an atomic identity mapping, duplicate response before stream admission,
and rebuild/recovery behavior before enabling them. Provider/model routing
remains unsupported. The full formatting gate initially found formatting in the clean tracked
`execution/local_deploy.rs`. That file was formatted without semantic changes;
`cargo fmt --check` subsequently passed on the current working tree. Strict
Clippy (`--all-targets -- -D warnings`) also passed on this snapshot. The complete
Rust test suite remains a separate gate; these checks do not establish parity.

### Admission and rebuild dependency

The coordinator appends the user event after the route has returned its stream.
The session lease serializes a session, but cannot guarantee a globally unique
client ID across sessions. The projection currently deletes and rebuilds only
`rust-chat:<session>:` rows; `require_native_history` treats a `user-…` row as
foreign. Consequently, changing the projected row ID alone would make the next
turn fail and could orphan a row during rebuild. Admission must atomically
reserve the global ID, user event, lifecycle/start frame and recoverable mapping,
with ownership and bounded-capacity checks, before returning the stream. Its
failure and cancellation behavior must be tested before enabling the field.
The foreign-history regression now explicitly covers a `user-…` ID; this does
not implement request admission or establish chat parity.

The coverage inventory gate initially failed on source drift in concurrent preview,
messenger, browser and tool changes, including two unmapped browser recording
tests. On 2026-11-13 the inventory was recaptured after reviewing the changes;
changed and new behavior remains pending. The inventory/claim validation gate
passes with 1,920 pending requirements. This is not an API parity measure.

The audit was rerun on an archive of committed revision `1eef42cc`, with all
17 available historical reports copied byte for byte. It failed with 151
changed sources, 22 unmapped gateway files, 134 invalid source parity entries
and 41 invalid test parity claims. It reported 2,533 pending requirements.
Two referenced historical reports are missing. The source and test results are
recorded by execution `01a255e7-9e8b-7859-9cfd-2007d71bde4c`. The preserved
failure audit is `.jait/artifacts/gateway-rust-readiness/coverage-audit-1eef42cc.json`.

The December 9 rerun after the contract lockfile refresh failed on 174 changed
source or test files, 35 unmapped gateway files, and missing historical reports
that invalidate 134 source and 41 declaration claims
(`01a25ac9-b42d-7ce3-9963-f0f26bc2fbe0`). An isolated recapture at `4dee2dd6`
identified 23 new runtime files and 12 new test files. Against that frozen
reference, the working native ledger lacks 57 source mappings and has 153
changed source digests (`01a25ad8-c971-70b7-9146-3ffb41e2e73d`). The per-path
triage is `.jait/artifacts/gateway-rust-readiness/coverage-recapture-4dee2dd6.json`.
Fresh TypeScript-backend evidence can be supplied through the documented
`--evidence-dir` option after the changed inventory rows are reviewed.

The December 9 source review found these candidate mappings for files missing
from the native component ledger. The focused TypeScript suites passed all 25
tests in the working tree at `ecc8a4a3` (`01a25ae3-3c05-73b2-9f5b-17fca491117d`).
The Rust test column identifies existing fixture entry points. Current composed
results and review of residual cases are required before awarding component
credit.

| Reference source | Rust behavior | Composed evidence to review |
| --- | --- | --- |
| [`routes/auth-methods.ts`](../packages/gateway/src/routes/auth-methods.ts) | [Auth router](../packages/gateway-rust/src/routes/auth.rs), [passkeys](../packages/gateway-rust/src/routes/auth/passkeys.rs), and [OIDC](../packages/gateway-rust/src/routes/auth/oidc.rs) | [Auth binary tests](../packages/gateway-rust/tests/binary_auth.rs) and the sign-in cross-restart checks above. |
| [`services/chat-usage-history.ts`](../packages/gateway/src/services/chat-usage-history.ts) | [Usage history](../packages/gateway-rust/src/services/chat_usage_history.rs) and the [owner-scoped route](../packages/gateway-rust/src/routes/chat_usage.rs) | `chat_usage_reports_owner_history_from_retained_context_flow` in [chat session binary tests](../packages/gateway-rust/tests/binary_chat_session_routes.rs). |
| [`meetings/configuration.ts`](../packages/gateway/src/meetings/configuration.ts) | [Encrypted settings, setup projection, and voice label](../packages/gateway-rust/src/services/meeting_recordings.rs) | `meeting_settings_and_live_preview_through_the_binary` and `meeting_dictation_label_persists_through_the_binary` in [plans binary tests](../packages/gateway-rust/tests/binary_plans_routes.rs). Review the settings tool caller separately. |
| [`meetings/participant-voices.ts`](../packages/gateway/src/meetings/participant-voices.ts) | [Participant store](../packages/gateway-rust/src/services/meeting_recordings/participant_voices.rs) and [collection and review routes](../packages/gateway-rust/src/routes/meeting_recordings/participant_voices.rs) | `voice_routes_through_the_binary` in [voice binary tests](../packages/gateway-rust/tests/binary_voice_routes.rs). |
| [`meetings/voice-profile.ts`](../packages/gateway/src/meetings/voice-profile.ts) | [Enrollment and matching](../packages/gateway-rust/src/services/meeting_recordings/voice_profile.rs) | Review the dictation and preview assertions in the [voice](../packages/gateway-rust/tests/binary_voice_routes.rs) and [plans](../packages/gateway-rust/tests/binary_plans_routes.rs) binary tests. |

The live HTTP inventory scanner stopped on three meeting-note routes added in
concurrent reference changes (`01a25ae4-be07-7d25-b27c-d97772cbbe95`). They are
`GET /api/meeting-recordings/notes`, `GET /api/meeting-recordings/notes/:id`, and
`PUT /api/meeting-recordings/notes/:id`. The API client calls all three. Review
the inventory and binary evidence after the in-progress meeting implementation
settles. [Reference routes](../packages/gateway/src/routes/meeting-recordings.ts) ·
[API client](../packages/api-client/src/meeting-recordings.ts).

The Rust chat usage binary test passed for the source mapped above
(`01a25af2-3376-78d9-bc21-e1f2b2574fa8`). It exercises authentication, owner
isolation, month and year buckets, retained aggregate and legacy round metrics,
configured-rate totals, and the private no-store response. The run started at
`c7fea357` with concurrent meeting changes in the working tree.

The WebSocket inventory now reads the eight inbound voice types from the Rust
voice client dispatcher. The [relay](../packages/gateway-rust/src/voice_assistant/relay.rs)
passes decoded client events to that dispatcher. Inventory freshness and all 75
scanner tests passed on frozen `c7fea357` plus the scanner changes
(`01a25af4-5187-7067-9cb4-878a1ff16653`, integrated as `fa4fb275`). The single
row without a directional Rust source reference remains `session.closed`, with
its declaration-only disposition. The live check still stops on the new meeting
note routes (`01a25af6-ed73-7e6d-839c-10b666b0da01`).

All four standalone voice WebSocket tests passed on `fa4fb275`
(`01a25af6-3078-719e-a1a3-562a4794fd85`). They cover relay with the owner's
settings, stop, wake-idle, and ordered transcript persistence. The composed
meeting settings, dictation label, job review/retry/restart, and voice route
cases passed at `4038257f` with the in-progress meeting implementation
(`01a25af8-9d27-7560-99a3-41ac9c3568b0`). The recorded Rust input hashes for both
runs matched the working files (`01a25b06-4e62-7d9c-8aa0-8e154d08c9bb`). The
eight TypeScript meeting-route cases passed against the working-tree reference
(`01a25b07-d415-799f-98a2-99cfda384afb`).

The three meeting-note routes are mounted under the existing owner guard on
both gateways. The scanner review covers three additional Fastify route sites
and the three matching API client calls. With the Rust notes router registered
as mounted in the scanner, the disposable source snapshot passed inventory
freshness and all 19 route and client scanner tests
(`01a25b0c-1d96-7762-bc6d-9e11958d2740`). All three rows are `native-untested`
pending explicit binary evidence and integration of the concurrent source.
[Reference routes](../packages/gateway/src/routes/meeting-recordings.ts) ·
[Rust notes routes](../packages/gateway-rust/src/routes/meeting_recordings/notes.rs) ·
[API client](../packages/api-client/src/meeting-recordings.ts).

The meeting-note source comparison found three differences. The reference
sends `Cache-Control: no-store` on note lookup 404s, accepts JSON numeric
representations of an integral revision such as `1.0`, and orders equal list
paths by descending ID. The candidate changes and regression assertions are in
`.jait/artifacts/meeting-note-http-parity.patch`. The candidate scanner changes
are in `.jait/artifacts/meeting-note-inventory-review.patch`. The HTTP patch
passed scoped formatting, and both patches apply to the inspected working
inputs (`01a25b0c-7cfc-73c8-add7-def6b9f859db`). The amended composed fixture
passed on an isolated copy of the pending Rust routes and meeting services
(`01a25b5e-92fe-74ea-854f-b60dd20913cc`). All nine selected TypeScript meeting
and Messenger route tests passed (`01a25b60-38dc-74f9-8ee0-091724e0ec33`).
The overlay with the pending client and gateway sources recorded all three
note routes against the passing fixture. Inventory freshness and all 57
selected inventory tests passed there (`01a25b63-30c0-7146-b504-24a27cc50d16`).
The mapping is saved in
`.jait/artifacts/meeting-note-http-parity-RCSyO0/meeting-note-evidence.patch`
for integration with the pending sources.

The standalone binary regression passed against the working-tree Meeting Notes
routes, schema and worker. It checked the owner guard, descending IDs for equal
paths, `no-store` on missing notes, fractional revision rejection, integral JSON
revision acceptance and stale-edit conflicts. Formatting and strict all-targets
Clippy passed on the same hashed inputs (`01a25c12-3945-7595-b1fd-6a528da0f3a9`,
`.jait/artifacts/meeting-note-contract-VJXcce/inputs.sha256`). The schema, worker
and composed fixture depend on the pending Meeting Notes integration.

The live native preflight still fails on a denominator of 405 against 430
reference paths and on stale source reviews
(`01a25b5b-8ba4-70b4-be92-3da490b817cc`). The governed coverage command also
failed because its evidence directory contains no reports matching the current
gateway and contract sources (`01a25b5d-fe88-7eb0-ba4f-c61a4336b3df`).

The meeting settings HTTP mapping also has a tool-path dependency. TypeScript
registers `settings.get` and `settings.update` when account settings are
available. The reference MCP tests passed all five cases, including account
ownership, approval, and private entry of the meeting credential
(`01a25af6-6f70-7e88-9bd7-331b1999ed3e`). The Rust meeting settings HTTP
handlers cover only part of this behavior. The Rust registry still needs
both settings tools wired through the authenticated account and consent paths.
[TypeScript registration](../packages/gateway/src/tools/index.ts) ·
[Tool implementation](../packages/gateway/src/tools/settings-tools.ts) ·
[Reference MCP tests](../packages/gateway/src/routes/mcp-settings.test.ts).

### Voice workspace WebSocket frames

Commit `576a1eb5` adds `workspace.context` and `workspace.navigate` to the
standalone voice socket. The composed test sends a workspace context from the
browser, checks the tool result against the authenticated owner's project and
active chat, and checks that navigation returns to the calling browser. It also
covers an invalid page and inaccessible identifiers. All five composed voice
WebSocket tests passed (`01a25b4f-ca18-70c8-8054-118d57701eae`). Formatting and
strict Clippy for all targets passed with the same five changed Rust files
(`01a25b5a-054a-7b5f-beb7-77dbd6b9cd07`).

The inventory snapshot with the in-progress TypeScript service, shared frame
types, and browser handler mapped both frames to the composed fixture. Inventory
freshness and 38 inventory tests passed in that snapshot
(`01a25b5b-1d42-7dc7-b737-cfffad414062`). The evidence mapping is saved in
`.jait/artifacts/voice-workspace-binary-aEQvr6/workspace-evidence.patch` for
integration with the reference changes. `session.closed` remains a
shared declaration with no reference sender or client handler. The live native
preflight found 430 reference inventory paths against 405 ledger entries and
stale source hashes (`01a25b5b-8ba4-70b4-be92-3da490b817cc`).
[Workspace handlers](../packages/gateway-rust/src/runtime/voice_assistant_ws/workspace.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_voice_assistant_ws.rs).

### Voice wake review

The standalone application mounts the Rust wake review handler with authenticated
account settings and the System One adapter. The reference route distinguishes
malformed JSON, oversized bodies, and unsupported media types. These assertions
passed in the ten-case reference run (`01a25b17-0e26-7f2c-b030-8588f655a81c`).
The Rust parser update and its focused checks are pending. The existing binary
fixture covers unauthenticated and inactive wake requests.
[Application wiring](../packages/gateway-rust/src/runtime/application.rs#L1304) ·
[TypeScript route tests](../packages/gateway/src/routes/voice-wake.test.ts) ·
[Binary fixture](../packages/gateway-rust/tests/binary_voice_routes.rs).

The Rust Unicode lookahead keeps some additional transcripts out of model
review. An exhaustive comparison with the TypeScript case-insensitive Unicode
property check found 1,509 additional rejected code points and zero additional
accepted code points on Node 22.22.1 and Rust 1.98.0
(`01a25b17-57c8-701c-8e93-1472d6a7ac92`). The reference test confirms that
`Hey Jay` followed by `U+093F` reaches model review. The web client activates
only after a successful affirmative response. The extra rejection therefore
leaves the client idle without sending the transcript to the provider.
[TypeScript classifier test](../packages/gateway/src/voice/wake-candidate.test.ts) ·
[Rust classifier](../packages/gateway-rust/src/voice/wake_candidate.rs) ·
[Web client](../apps/web/src/hooks/useWakeWord.ts#L128).

### Messenger notification image access

Commit `0cd3f890` restricts notification image lookup to a known event in
the authenticated owner's visible, joined room. The composed binary test
covered a second gateway account and the hide, unhide, leave, and join
transitions. The binary test and strict all-target Clippy passed in
`01a25b76-4eef-723c-a9fe-9efe36756211`. Six focused TypeScript notification
route and service tests passed in `01a25b78-b8c3-7085-8bf0-99cfb573891c`.
Encrypted previews are covered by the separate composed run below.
[TypeScript service](../packages/gateway/src/services/messenger-service.ts) ·
[Rust route](../packages/gateway-rust/src/routes/messenger.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger sender notification avatar fallback

Commit `2d62327c` refreshes a missing or stale sender notification avatar from
Matrix membership and profile data. The authenticated owner's visible joined
room and event determine the sender. The lookup shares a four-second deadline
across Matrix requests and checks the session generation and room visibility
again before returning. The composed test verified the membership-to-profile
fallback, duplicate media suppression, and rejection of an unknown event or
another owner's request before the lookup. The composed test and strict
all-target Clippy passed (`01a25b7b-0798-74e1-8a26-3fc8fc9c08f3`). Formatting
passed and the recorded hashes matched the committed files
(`01a25b81-bf34-768a-9cf9-91281fa9147a`). Room avatar composition is
covered by the separate Teams run below.
[TypeScript service](../packages/gateway/src/services/messenger-service.ts) ·
[Rust route](../packages/gateway-rust/src/routes/messenger.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger notification artwork rendering

Commit `de889958` renders notification artwork as JPEG with bounding boxes of
192 pixels for avatars and 384 pixels for previews. The renderer honors EXIF
orientation, avoids enlargement and enforces the input pixel and output byte
limits. The composed test verified JPEG dimensions, media authorization,
malformed data rejection and the no-store response. The composed test,
formatting and strict all-target Clippy passed with matched source hashes
(`01a25b84-e0b5-7354-aa41-5bb7a5298ba5`, verified again before committing in
`01a25b92-bd55-7922-8e2d-593e4a80cc7f`).

The local comparison with the TypeScript renderer matched dimensions for
EXIF-rotated JPEG, PNG, GIF, WebP and LZW RGB TIFF and matched rejection of
malformed and oversized inputs. It reproduced a gap for JPEG-compressed
YCbCr TIFF (`01a25b8a-ba1b-7a9e-a4c0-d3098a19d527`, independently reproduced in
`01a25b89-aa31-7720-8ca7-dfba1f40d9ff`). SVG and HEIF decoding also remain
open for avatars. The Teams avatar collage is tracked separately from this
renderer.
[TypeScript service](../packages/gateway/src/services/messenger-service.ts) ·
[Rust route](../packages/gateway-rust/src/routes/messenger.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger encrypted attachments and preview eligibility

Commit `60f8f709` resolves Matrix v2 encrypted attachment references through the
existing authenticated media download. It verifies the SHA-256 digest before
AES-256-CTR decryption. Notification previews require an `m.image` event with
PNG, JPEG, WebP or GIF MIME metadata. The composed test verified encrypted
media downloads and previews, plain media, corrupted ciphertext rejection and
an ineligible TIFF preview. Formatting and strict all-target Clippy passed in
the same run (`01a25b97-ffd5-7751-985d-56894b587497`). The tested file hashes
matched at commit (`01a25b9c-94f9-7e29-876c-81acdd02643b`).
[TypeScript service](../packages/gateway/src/services/messenger-service.ts) ·
[Rust route](../packages/gateway-rust/src/routes/messenger.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger Teams room avatars

Commit `f220ccf8` derives Teams room avatars from Matrix room, bridge and
membership state. It honors explicit room artwork and authoritative `m.direct`
updates, resolves eligible member media concurrently within the existing
notification deadline, and suppresses duplicate images. The composed test verified
ICU tile ordering, fallback, owner isolation, direct and group transitions,
and room departure. The same run passed strict all-target Clippy and formatting
(`01a25ba1-3b92-7c17-8072-291b61941d4c`). All recorded source hashes matched
at commit (`01a25ba8-41aa-7236-b736-af5f88b5eead`). An isolated serialization
check verified direct-room and membership state and the explicit avatar cleared
state (`01a25ba3-043b-7671-9758-d8d54379a5dd`).
[TypeScript service](../packages/gateway/src/services/messenger-service.ts) ·
[Rust room state](../packages/gateway-rust/src/routes/messenger/room_state.rs) ·
[Rust collage](../packages/gateway-rust/src/routes/messenger/collage.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger event redactions

Commit `cb22f1ff` removes Matrix events redacted in place or by an explicit
redaction. The Rust session persists the affected event IDs per room so a
replayed sync or delayed send acknowledgement cannot restore the original.
Both notification artwork routes use the room-scoped visibility check before
fetching media and recheck it before returning the image. The TypeScript
service applies the same redaction visibility rule when projecting messages.

The composed Messenger regression exercised late and inline redactions,
room isolation, stale replay, notification image and avatar responses, and a
send acknowledged after the redaction. Formatting and strict all-target
Clippy passed in the same run (`01a25bb9-69ed-7b49-af22-9c3c70c88a9d`). The
recorded hashes matched at commit (`01a25bbe-5c6a-7b8d-8078-502abb586778`). The
isolated persistence check covered legacy session loading, idempotent merge,
save and reload, and replay (`01a25bab-72e7-7ddd-bd91-4aee24fb7f06`).
[TypeScript service](../packages/gateway/src/services/messenger-service.ts) ·
[Rust route](../packages/gateway-rust/src/routes/messenger.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger Matrix replacements

Commit `c3044539` sends Matrix replacement events for the caller's own text
and notices. The selected edit has the same sender as its original and uses
the newest replacement timestamp. Redacting the newest replacement falls
back to the next surviving edit. The original retains its ID and timestamp.

The composed Messenger regression, formatting, and strict all-target Clippy
passed (`01a25bbe-9fab-71e5-8aac-e0bac316d6db`). The recorded hashes matched at
commit (`01a25bc8-06f4-7121-bc0e-1b44ac3fe85a`). The isolated projection check
covered same-sender validation, ordering, and redaction fallback
(`01a25bbd-8d45-7fd7-a500-bdc99c656967`). Legacy persisted events without a
Matrix message type still require verified type data before an outgoing edit.
[TypeScript service](../packages/gateway/src/services/messenger-service.ts) ·
[Rust route](../packages/gateway-rust/src/routes/messenger.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger direct rooms

The web store sends `action: open` with a Matrix user ID. The TypeScript
service reuses a joined room when exactly two Matrix users are joined and
one is the requested user. Otherwise it creates a direct room using the
`trusted_private_chat` preset and Megolm initial state. The Rust route uses
owner-scoped joined membership for the same decision and waits for sync to
populate the new room.

TypeScript supplies `GatewayMatrixClient` with a crypto store.
`matrix-bot-sdk@0.8.0` encrypts the event in `MatrixClient.sendEvent` when
`isRoomEncrypted` is true. The native send and edit paths require sync to
establish that a joined room is unencrypted and reject unknown or encrypted
rooms. Native Megolm sending remains an open parity requirement.

The composed Messenger regression covers room reuse, the upstream create
request, owner isolation, sync-driven discovery and rejection without an
upstream plaintext send both before and after the encrypted room arrives
(`01a25c2b-835a-7c54-83f7-039406030343`).
[Web store](../apps/web/src/lib/messenger/gateway-store.ts#L500) ·
[TypeScript crypto store](../packages/gateway/src/services/messenger-service.ts#L883) ·
[TypeScript open command](../packages/gateway/src/services/messenger-service.ts#L1410) ·
[SDK lock entry](../bun.lock#L2537) ·
[Rust route](../packages/gateway-rust/src/routes/messenger.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger room visibility

Hide and unhide write `net.jait.hidden` room account data as the connected Matrix
user. The native route applies the flag after the homeserver acknowledges the
write and merges subsequent room account-data updates. Sync batches that omit
this account-data event preserve the saved flag.

The composed Messenger regression covers owner scoping, hide and unhide,
upstream rejection, remote synchronization, and notification-image visibility
(`01a25c33-7a13-7f2d-b310-005181e0ca3d`).
[TypeScript sync](../packages/gateway/src/services/messenger-service.ts#L1146) ·
[TypeScript command](../packages/gateway/src/services/messenger-service.ts#L1484) ·
[Rust route](../packages/gateway-rust/src/routes/messenger.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger read markers and unread counts

The standalone Matrix route advances `m.fully_read` and `m.read` through the
homeserver and writes the manual `m.marked_unread` flag separately. Room
snapshots project unread counts from the timeline baseline, the connected
user's receipts, and their own messages. The composed Messenger regression
covers owner scoping, history baseline initialization, ignored receipts from
other users, remote manual flags, encrypted relations and redactions, and
recovery when the marker succeeds before the account-data write is rejected.
The composed regression, formatting, and strict Clippy passed in
`01a25c3d-e46b-78fc-8f31-8828b4f41cc2`. The Rust input hashes matched before the
scoped commit.
[TypeScript unread projection](../packages/gateway/src/services/messenger-service.ts#L413) ·
[TypeScript read command](../packages/gateway/src/services/messenger-service.ts#L1433) ·
[Rust route](../packages/gateway-rust/src/routes/messenger.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger Matrix membership commands

Join, leave, and remove now send the corresponding Matrix requests using the
connected owner's session. Join becomes visible when sync reports membership.
Successful leave invalidates an in-flight sync response that predates the
homeserver acknowledgement. If remove leaves the room but forget fails, the
retained room is left and a retry issues only forget.

The composed Messenger regression covers the Matrix request order, rejection,
delayed sync, room and notification visibility, and owner isolation. The
regression, formatting, and strict all-target Clippy passed on the same
hashed Rust inputs (`01a25c4e-58fa-7e61-af81-22286909805b`).
[TypeScript commands](../packages/gateway/src/services/messenger-service.ts#L1385) ·
[Rust route](../packages/gateway-rust/src/routes/messenger.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger invitation lifecycle

The standalone Matrix route reads stripped invite state and reports `invite`
membership to the connected owner's client. An accepted invite becomes `join`
when confirmed by Matrix sync. Decline uses the Matrix leave operation. The
composed regression checks the pending invitation snapshot, the transition
through sync, decline, and rejection of attachment uploads while invited.
Formatting, strict all-target Clippy and the composed regression passed with
matching source hashes in `01a25c6d-ec24-7eeb-8ca1-672b8e742548`.
[TypeScript sync handling](../packages/gateway/src/services/messenger-service.ts#L1021) ·
[Rust route](../packages/gateway-rust/src/routes/messenger.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Live Meeting Notes and Workspace contracts

The refreshed standalone fixture verifies the owner-scoped Meeting Notes list,
read and revision-checked update routes. It also checks recovery from a failed
notes write. The voice socket fixture verifies that workspace context and
navigation stay with the calling browser. Both passed against matching Rust
inputs from the working tree at `20eebeb8` in
`01a25c7b-4de9-7ff3-93d1-aebe33123a23`. The TypeScript meeting-recording suite
passed eight tests in `01a25c77-02ce-771d-a138-6c67747b8804`. The updated live
API inventory and 131 tooling tests passed in
`01a25c7b-e38c-7fba-9d67-fee50759626b`. The live inventory includes new reference
sources and client call sites from the working tree.
[Meeting Notes fixture](../packages/gateway-rust/tests/binary_plans_routes.rs) ·
[Workspace fixture](../packages/gateway-rust/tests/binary_voice_assistant_ws.rs) ·
[TypeScript routes](../packages/gateway/src/routes/meeting-recordings.ts).

### Messenger Teams invitation queue

The standalone Matrix route queues incoming Teams bridge invites addressed to
the connected user from `@teamsbot` on that user's Matrix domain. Joins are
serialized for each owner. Matrix rate-limit responses delay the head of the
queue, and successful manual membership changes retire the corresponding work.
Matrix sync confirms the resulting membership.

The composed Messenger regression covers same-domain eligibility, invite target
validation, and retry order. It passed with formatting, strict all-target Clippy,
and matching Rust input hashes in `01a25c73-25d2-799e-8cfa-cc162fc20632`.
[TypeScript Teams invite handling](../packages/gateway/src/services/messenger-service.ts#L1233) ·
[Rust queue](../packages/gateway-rust/src/routes/messenger/teams_invites.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger attachment sending in plaintext rooms

The standalone Matrix route uploads the attachment using the connected owner's
session and sends the matching `m.image` or `m.file` event in rooms confirmed
as unencrypted. Snapshots and authenticated search return the attachment
metadata used by the web client. The composed regression checks filename
encoding, upload order and failure, owner isolation, rejection before uploading
to an encrypted room, and subsequent media retrieval.

TypeScript encrypts the media and room event for encrypted rooms. The Rust
route rejects that send until the active transport can encrypt both, so a
client cannot retry an encrypted-room attachment by sending its bytes in
plaintext through this command. Encrypted attachment sending remains open.

The composed regression, formatting, strict all-target Clippy and Rust input
hash check passed in `01a25c69-f82a-7c32-bc85-f4f3b953b735`. The focused
TypeScript Messenger and WebSocket suites passed all 98 tests under Vitest
in `01a25c64-3aa8-7a6c-f181f49c55e8`.
[TypeScript attachment command](../packages/gateway/src/services/messenger-service.ts#L1498) ·
[Rust route](../packages/gateway-rust/src/routes/messenger.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger room previews

The standalone Matrix snapshot follows timeline order when selecting the latest
visible event. Pending invitations use `Invitation` and empty joined rooms use
`No messages yet`. An attachment summary follows the latest visible event and
uses a whitespace-normalized filename and the existing image size limit.

The composed Messenger regression covers both empty-room previews, the latest
attachment with out-of-order timestamps, and omission when a text message
follows an attachment. The regression, formatting, strict all-target Clippy,
and Rust input hash checks passed in `01a25c84-9879-700e-8387-5cc0b7356b98`.
[TypeScript summary](../packages/gateway/src/services/messenger-service.ts#L1206) ·
[Rust route](../packages/gateway-rust/src/routes/messenger.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger sender profiles

The standalone Matrix gateway includes member display names and avatar MXC URLs
in selected-room messages and authenticated search results. Room summaries
include the latest sender's profile from the same cached room member state.
The composed fixture checks all three responses, including Matrix ID fallback
for a sender without a cached member profile.

The composed Messenger regression, formatting, strict all-target Clippy and
Rust input hashes passed in `01a25c8a-333d-7980-9946-2d3b381ba07d`. All 52
live TypeScript Messenger service, bridge, notification image and assistant tool
tests passed in `01a25c8c-abfc-7ccc-8746-ab7d151e7c9c`.
[TypeScript serialization](../packages/gateway/src/services/messenger-service.ts#L780) ·
[Rust route](../packages/gateway-rust/src/routes/messenger.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger formatted bodies

Selected-room messages and authenticated search return `formattedBody` for
readable Matrix HTML messages. A same-sender edit supplies the visible text and
HTML together. The composed fixture checks search and snapshot equality, edit
precedence, and omission for an unrecognized format.

The composed Messenger regression, formatting, and strict all-target Clippy
passed in `01a25cb1-9c72-7e6a-ab7e-636eb7105de9`. The Rust input hashes matched
in `01a25cbb-8968-76ee-af33-25dcb3b74832`.
[TypeScript serialization](../packages/gateway/src/services/messenger-service.ts#L780) ·
[Rust route](../packages/gateway-rust/src/routes/messenger.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger thread roots

Matrix thread replies retain `threadRootId` in the selected-room snapshot and
in authenticated search. A same-sender edit updates message content while the
original controls its thread root. A missing parent does not hide a reply.
Reactions, receipts, and unrelated relations do not become timeline messages.

Formatting, the composed Messenger regression, all 12 reference differential
tests, and strict all-target Clippy passed in
`01a25ccc-7382-7214-8116-4ee13514aaa3` with matching input hashes.
[TypeScript serialization](../packages/gateway/src/services/messenger-service.ts#L750) ·
[Rust projection](../packages/gateway-rust/src/services/messenger_service.rs) ·
[Differential fixture](../tests/contract/tests/gateway_rust_messenger_presence.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger reply previews

Snapshot and authenticated search return `replyTo` using the active Matrix
parent event. The composed fixture covers an edited parent, an encrypted
parent, a hidden reaction, and a missing parent. Matrix thread fallback is
suppressed only for literal `true` with a nonempty thread root.

Formatting, the composed Messenger regression, all 12 reference differential
tests, and strict all-target Clippy passed against matching input hashes in
`01a25cd7-6d50-74db-bd07-96d8bd936b74`. The run used the working-tree source
with the reply patch applied. The parent revision was `0479e453`.
[TypeScript serialization](../packages/gateway/src/services/messenger-service.ts#L750) ·
[Rust projection](../packages/gateway-rust/src/services/messenger_service.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger Matrix relation visibility

The standalone Matrix timeline hides plaintext and encrypted events with a
non-thread relation kind. An active encrypted event hidden from the timeline
can still supply a reply preview. The composed fixture verifies both timeline
exclusion and search exclusion. Cached events written by earlier Rust builds
lack the relation kind. Their previous visibility persists until Matrix returns
the event again, so restart parity for those caches remains open.

Formatting, the composed Messenger regression, all 12 reference differential
tests, and strict all-target Clippy passed against matching input hashes in
`01a25cde-e510-710b-ac7b-53675526ce71`. The run used the working-tree source
with the timeline patch applied on `6da318ba` and included unstaged Teams
changes in the host-port service. The standalone route and composed fixture
match the tested inputs.
[TypeScript serialization](../packages/gateway/src/services/messenger-service.ts#L750) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger UTF-16 reply preview boundary

The standalone Matrix snapshot and search response preserve all 300 UTF-16
code units of a reply preview, including an escaped lone high surrogate when
truncation splits a supplementary character. This matches the TypeScript
serializer's `slice(0, 300)`. The composed fixture checks the raw JSON boundary
for both responses because conversion to Rust strings loses lone surrogates.

Formatting, the composed Messenger regression, all 12 reference differential
tests, and strict all-target Clippy passed in
`01a25ce9-119e-72b3-85fe-d1f2344a8d2c`. The execution used the working tree
based on `694b121b`. Hashed inputs include the standalone route and composed
fixture from this increment, plus unstaged Rust and TypeScript Messenger
service changes. Other unstaged inputs included Teams host-port changes, so
this execution records focused working-tree evidence.
[TypeScript serialization](../packages/gateway/src/services/messenger-service.ts#L780) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger Matrix sync readiness

A restored direct Matrix session reports reconnecting until this gateway process
successfully syncs. A failed sync adds an interruption error while the saved room
snapshot remains readable. A later successful sync restores readiness. The
composed Messenger fixture covers interruption, recovery, and restart with a
persisted Matrix session.

Formatting, the composed Messenger regression, all 12 reference differential
tests, and strict all-target Clippy passed in
`01a25cf3-a70e-76f7-a613-04fa4ce52f2a`. Recorded hashes match the tested working
tree based on `4abed15b`. The run included unrelated unstaged inputs, including
Rust and TypeScript Messenger service changes, Teams host-port changes, and
meeting changes. This execution records focused working-tree evidence.
[TypeScript readiness](../packages/gateway/src/services/messenger-service.ts) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger replies to Matrix edit events

A reply targeting an edit event uses that event's ID, sender, and original
fallback body. The edit stays hidden in the timeline and search. Older cached
edits can supply the replacement body until sync returns the original fallback.
The composed Messenger regression asserts both the preview and edit exclusion.

The composed regression, all 12 reference differential tests, and strict
all-target Clippy passed in `01a25cfb-45ae-727a-8e35-d9e053883f83`. The combined
run exited 1 after the checks, and HEAD advanced from `a54b5d22` to `910aae2c`
during verification. The ancestry and all 57 recorded input hashes checked
out at the new HEAD in `01a25d15-b6b3-7124-91b7-aa3c5617e219`. The run used
working-tree inputs that included unrelated unstaged service changes. This
records focused working-tree evidence.
[TypeScript serialization](../packages/gateway/src/services/messenger-service.ts#L780) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger Matrix typing indicators

The standalone Matrix sync loop projects remote typing names in both the room
summary and selected room. It filters the signed-in user and malformed IDs,
limits the display to five names, holds short WhatsApp pulses, and clears
indicators on expiry or sync interruption. Typing stays in memory and change
notifications are scoped to the Matrix session owner.

The two reference tests passed in `01a25d03-6e43-73bc-8593-dc4e11487ae1`.
The two Rust unit tests passed in `01a25d16-7004-760e-a1a9-1219f934a8fb` before
that run's composed check hit an older executable. The rebuilt composed
Messenger test and strict all-target Clippy passed in
`01a25d1d-9052-73d0-a8c0-75d12907b3b4`. The bundle exited 1 because five
other Rust inputs changed. All four files in this typing patch match the
recorded input hashes at `dc26606b`. This records focused working-tree
evidence. The governed coverage gate needs a frozen source revision.
[TypeScript service](../packages/gateway/src/services/messenger-service.ts) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger Matrix bridge labels

Commit `7c086f46` projects the service and network labels from Matrix bridge
state into standalone Messenger snapshots. The reference label selection uses
bridge state ordering and known protocol names, including case-insensitive
WhatsApp IDs. The network label uses bridge metadata. The composed test checks
both fields, and the unit test checks state precedence and UTF-16 truncation.

Formatting, the composed Messenger regression, the bridge label unit test and
strict all-target Clippy passed on the frozen candidate
(`01a25d2f-2e2b-7a95-84a7-f1cbe4190740`). The four committed blobs matched the
candidate hashes (`01a25d41-4017-7bff-9d6b-da64f165fac2`).
[TypeScript service](../packages/gateway/src/services/messenger-service.ts) ·
[Rust bridge state](../packages/gateway-rust/src/routes/messenger/room_state.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger presence from Matrix sync

Commit `f7c05d7c` consumes Matrix sync presence into the owning session and
projects it for room peers and selected-room senders. The composed fixture
checks that synthetic offline presence in a bridged room appears as unknown
for the peer and is omitted for message senders, while Matrix senders retain
offline presence. A unit regression checks that sync refreshes the reply
fallback of an older cached edit.

Formatting, the composed Messenger regression against a private hashed
executable, the cached-edit unit regression, and strict all-target Clippy
passed in `01a25d5c-a6fb-79df-8fc8-98516c904a07`. All 773 recorded inputs
matched the committed tree (`01a25d75-512b-7ec2-b1a6-f05f2db70907`). The
live governed preflight still reports TypeScript reference drift
(`01a25d5e-a54d-78da-832c-65c6df283436`).
[TypeScript service](../packages/gateway/src/services/messenger-service.ts) ·
[Rust sync and projection](../packages/gateway-rust/src/routes/messenger.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger room metadata across Matrix syncs

Commit `0a0e3932` retains name, avatar, aliases and room classification across
incremental syncs and clears metadata when state events supersede it. The
composed Messenger fixture covers room projection and updates in the same
HTTP and WebSocket flow. The unit regression covers retained and superseded
room state.

The composed regression, unit regression and strict all-target Clippy passed
in `01a25da9-1144-7464-8c7e-a8b3511d4701`. The staged candidate matched all 827
recorded inputs in `01a25db4-8bfa-72d5-87a5-984bf0238068`.
[Room state](../packages/gateway-rust/src/routes/messenger/room_state.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger assistant reads

Commit `96e199be` wires the owner-scoped Matrix read handler into project
chat, MCP, direct tool execution, and scheduled execution. The composed
Messenger fixture exercises tool policy, opt-in and owner isolation. Six
composed cases, the removed scheduler owner regression, and strict all-target
Clippy passed on the frozen candidate (`01a25db6-c6d1-7489-b058-f01626ea1d1c`).
All 828 recorded inputs matched the commit candidate
(`01a25dca-0712-75be-8c59-d621532dfe8e`). A separate full library run exposed a
room-name query failure. Full assistant verification is pending that correction.
[Assistant handler](../packages/gateway-rust/src/routes/messenger/assistant.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Messenger search and snapshot contracts

The direct-session search in `56ad98b4` uses the TypeScript `{ roomId,
roomName, message }` envelope, accepts one trimmed query, skips unreadable
encrypted events, sorts matches newest first, and returns at most 50 hits.
The 46 TypeScript Messenger service tests passed with the reference fixture in
`5862908c` (`01a25bcf-4412-7ff1-9786-93b42b8fcb31`). The composed Rust test,
formatting, and strict all-target Clippy passed
(`01a25bd2-82e4-721e-92e3-78517ba17775`), and the Rust input hashes matched
at commit (`01a25bd5-8581-7edc-96a4-516d8bf18fdb`). This test covers a loaded
Matrix session, including duplicate query validation, Unicode matching, and
the result limit.

The TypeScript inbox HTTP route searches the owner's gateway-owned Matrix
connection. The production web provider constructs `GatewayMessengerStore`.
The older `bindMessengerAssistant` helper has only test callers. Its search
response contains `data.messages`. The former Rust HTTP fallback read
`data.results` and could return flat records. Commit `2cccfb72` keeps HTTP
inbox search on the Matrix connection and tests an empty result even when a
browser is registered. Both composed tests, formatting and strict Clippy
passed (`01a25bed-6469-7f0a-84b9-4ccb0877fd30`). The tested hashes matched
at commit (`01a25bf6-707e-7da5-81e3-51ba628f27a1`). The updated manifest records
three browser RPC frames as awaiting composed evidence. API inventory freshness
and all 75 scanner tests passed on the archived commit candidate
(`01a25bf5-80da-7013-abab-17c6fd1547f8`). [HTTP route](../packages/gateway/src/routes/messenger.ts#L239) ·
[Web provider](../apps/web/src/components/messenger/messenger-provider.tsx) ·
[Browser assistant transport](../apps/web/src/lib/messenger/assistant-transport.ts) ·
[Reference WebSocket test](../packages/gateway/src/ws.test.ts#L183).
The live TypeScript service and WebSocket suites passed all 98 tests
(`01a25bd9-71aa-7648-9269-3f109d8b8e62`). The Rust application constructs the
browser bridge and a separate HTTP service. The host-port Messenger service
already contains room projection and pagination logic, but the live HTTP
service imports only its URI and homeserver helpers. Reuse shared logic as the
service is wired and verify gateway-owned assistant dispatch in the binary.
[Application composition](../packages/gateway-rust/src/runtime/application.rs#L2018) ·
[Host-port service](../packages/gateway-rust/src/services/messenger_service.rs).

Commit `45fd4146` verifies the browser bridge directly over real WebSockets.
The regression covers owner registration, rejection of a different user's
reply, delivery of the owner's reply and access revocation. The focused run
passed (`01a25bdf-8297-7ed7-bb4b-437c281f84d7`) and the tested hashes matched
at commit (`01a25bed-186b-7549-a99e-8992056c31a7`). This test starts the Rust
WebSocket hub directly. The production TypeScript route installs the gateway
Matrix handler on the same bridge as the registered assistant tools. The
bridge gives that handler priority over browser RPC. The production web
provider uses the HTTP store and has no caller for the legacy browser binding.
The Rust application now installs the gateway handler on the same bridge
used by the assistant tool registry. The web provider constructs the HTTP
store, and the legacy browser binding has only test callers. Keep
`messenger.register`, `messenger.request` and `messenger.result` as legacy
candidates with hub-level evidence.

The Rust hub regression and the composed HTTP inbox-search regression both
passed on `23398715` (`01a25e38-7029-70da-97c6-32a81851e23e`). The hub fixture
checks positive browser RPC and revocation when the gateway handler is absent.
The composed fixture registers a browser socket and checks that HTTP search
finishes through the gateway without sending `messenger.request`. The
TypeScript hub regression covers the same owner, forged reply and revocation
cases (`01a25e1f-5aec-7365-99b0-6c4a92714206`). Composed assistant-tool dispatch
through an authenticated Matrix connection still needs a positive fixture.
[Reference dispatch priority](../packages/gateway/src/services/messenger-bridge.ts) ·
[Rust application wiring](../packages/gateway-rust/src/runtime/application.rs#L1035) ·
[Rust tool registry](../packages/gateway-rust/src/runtime/chat_tools.rs#L540) ·
[Rust hub fixture](../packages/gateway-rust/tests/binary_ws_messages.rs#L1271) ·
[Composed HTTP fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs#L3118).

The web Messenger store consumes `snapshot.session`, `snapshot.status`, the
selected room's top-level `snapshot.messages`, and room membership and numeric
unread counts. Commit `45acd57c` aligns the envelope and selected timeline.
The focused composed test, formatting, and strict Clippy passed
(`01a25bd6-b186-70c3-a8e8-4b846f8cddb9`). The source and fixture hashes
matched at commit (`01a25bdc-780b-7d99-9d13-636608a5c241`). Remaining
snapshot behavior includes bridge source and membership metadata, read receipts
and unread counts, timeline pagination, and reconnect and error transitions.
The current native `earlier` action returns success for a known room without
fetching Matrix history. The reference keeps a `prev_batch` cursor and derives
`hasEarlier` and `historyLimited` from the cursor and timeline size.
[Shared snapshot contract](../packages/shared/src/messenger.ts#L207) ·
[TypeScript service](../packages/gateway/src/services/messenger-service.ts#L581) ·
[Web store](../apps/web/src/lib/messenger/gateway-store.ts#L237) ·
[Rust route](../packages/gateway-rust/src/routes/messenger.rs).

The composed command handler also creates a synthetic room ID for `open` and
handles join, leave, read, unread, hide, unhide, and removal as local state
changes. The reference sends the corresponding Matrix requests. In particular,
`open` reuses a joined direct conversation or requests an encrypted Matrix
room, and `read` advances the loaded event receipt and updates account data.
The host-port connection already models these commands. The production
router and assistant dispatch need to share the same owner connection and
serialization boundary so room changes, assistant access, and sync observe
one state. [Reference connection command](../packages/gateway/src/services/messenger-service.ts#L1321) ·
[Composed command](../packages/gateway-rust/src/routes/messenger.rs#L2386) ·
[Host-port command](../packages/gateway-rust/src/services/messenger_service.rs#L1515).

### Messenger Matrix history pagination

The composed gateway now resumes backward Matrix pagination from the room's
`prev_batch` cursor, merges older messages in chronological order, and stops
at a repeated or exhausted cursor. The composed regression checks a page with
only state events, overlapping messages, the final cursor, and rejection
before Matrix access for a different Jait user. The regression, formatting and
strict all-target Clippy passed with matching inputs for `03917c40`
(`01a25bf6-9f5c-7cbb-8685-f6e3590c4bd6`).
[Rust command](../packages/gateway-rust/src/routes/messenger.rs) ·
[Composed fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs).

### Meeting Notes inventory drift

The working-tree scanner expects 17 meeting registrations and finds 20. The
three additional routes list, read, and update meeting notes. The route and
client scanners identified those three HTTP methods and counted 20 dynamic
client sites (`01a25bda-00a2-7b30-a547-13473e7276cd`). The working-tree web
component calls all three methods, and the Rust meeting router merges the
corresponding note router. Refresh the reviewed counts and mounted-source
mapping with the meeting source integration and verify the owner and revision
contracts in the binary. The scanner evidence establishes route presence.
[TypeScript registrations](../packages/gateway/src/routes/meeting-recordings.ts#L141) ·
[API client](../packages/api-client/src/meeting-recordings.ts#L31) ·
[Rust mount](../packages/gateway-rust/src/routes/meeting_recordings.rs#L67).

The inventory generator and freshness check passed on a copy of the live
scanner inputs with the meeting registration counts, note mount and browser
notification-avatar request reviewed (`01a25bf4-6073-74b0-b3d5-c0297db54f5e`).
The browser request uses the configured gateway URL with the literal
`POST /api/messenger/notification-avatar` path. Its matching TypeScript and
Rust handlers are already present. The generated copy maps all three note
routes to `routes/meeting_recordings/notes.rs` and leaves them untested until
composed route evidence is available. The same copy identified two new
WebSocket rows with Rust source references and no composed test mapping:
`workspace.context` inbound and `workspace.navigate` outbound.
[Web notification request](../apps/web/src/lib/messenger/notification-avatar.ts#L35).

The existing Meeting Notes composed test passed for list, read, and edits with
a stale revision. The same run passed the voice workspace regression, which
sends `workspace.context`, checks owner-scoped context, and observes
`workspace.navigate` on the requesting browser
(`01a25bf8-5c79-71c0-9e0c-f8d5e4cd92c8`). Its source hashes matched before the
subsequent Meeting Notes contract edits.
[Meeting fixture](../packages/gateway-rust/tests/binary_plans_routes.rs) ·
[Voice workspace fixture](../packages/gateway-rust/tests/binary_voice_assistant_ws.rs#L850).

### Test fixtures surfaced by the native source inventory

The inventory drift review found three files whose only TypeScript consumers
are tests (`01a25b7b-3c8b-721f-9d4d-beb871e24366`). Their disposition applies to
replacement behavior. The governed inventory still needs to record the rows.

| Reference source | Disposition |
| --- | --- |
| `routes/plan-runs-crash.fixture.ts` | The [restart test](../packages/gateway/src/routes/plan-runs-restart.test.ts#L59) launches this helper to seed and interrupt a run. Keep restart recovery in scope and classify the helper as a test fixture. |
| `surfaces/browser-bench/fixture-site.ts` | The [browser speed integration test](../packages/gateway/src/surfaces/browser-speed.integration.test.ts#L4) starts this local test site. Classify it as a benchmark fixture. |
| `surfaces/browser-bench/flow.ts` | The [browser speed integration test](../packages/gateway/src/surfaces/browser-speed.integration.test.ts#L5) imports the driver and timing utilities. Classify them as benchmark infrastructure. |

### Client routes without a matching TypeScript registration

The five client-only rows in the mounted API inventory have composed Rust test
mappings. The browser, CLI and settings clients use these paths in addition to
the registered TypeScript API. [Generated inventory](../packages/gateway-rust/docs/api-inventory.md).

| Client path | Reference disposition |
| --- | --- |
| `POST /api/chat/cancel` | The CLI posts the session ID in the body. TypeScript registers cancellation at `POST /api/sessions/:sessionId/cancel`. Retain the Rust alias for the CLI and compare cancellation semantics at the shared session route. [CLI](../packages/cli/src/lib/chat-gateway.ts#L84) · [TypeScript route](../packages/gateway/src/routes/chat.ts#L6300). |
| `POST /api/jait-todos/:id/work` | The Todo UI enables work actions when the repository list response advertises `workActionsAvailable`. TypeScript returns `todos` alone. Retain the Rust work action under the advertised capability. [Todo client](../apps/web/src/components/todo/TodoPage.tsx#L981) · [TypeScript list](../packages/gateway/src/routes/repo-proposals.ts#L157) · [Rust list](../packages/gateway-rust/src/routes/repo_proposals.rs#L217). |
| `POST /api/jait-todos/:id/start` | The same capability controls the start action. The client sends the current revision, and the composed Rust fixture covers the work and start routes together. [Start client](../apps/web/src/lib/agents-api.ts#L1108) · [Rust fixture](../packages/gateway-rust/tests/binary_repo_proposals_routes.rs). |
| `GET /api/projects/:id/skill-proposals` | Skill Settings calls project proposal routes directly. The mounted TypeScript inventory has no project proposal route. Retain the Rust owner-scoped client contract and its separate composed evidence. [Web consumer](../apps/web/src/components/settings/SkillProposalReview.tsx#L71) · [Rust fixture](../packages/gateway-rust/tests/binary_coverage_100_batch4.rs). |
| `POST /api/agents/:agentId/github-app/installation-url` | The GitHub connection UI uses the gateway's installation URL when it advertises `x-jait-github-installation-flow: stateful`. The TypeScript route list exposes the direct installation attachment and lets the client use the GitHub app's installation page. The Rust fixture calls the advertised endpoint after registering the app. [Connection UI](../apps/web/src/components/manager/agent-github-connection.tsx#L186) · [Client request](../apps/web/src/lib/agents-api.ts#L619) · [TypeScript registration](../packages/gateway/src/routes/agent-github-apps.ts#L163) · [Rust fixture](../packages/gateway-rust/tests/binary_agent_github_apps.rs#L296). |

### Additional Rust route candidates

The inventory lists literal Rust router registrations separately from supported
HTTP method and path pairs. Review the additional candidates by the behavior
that reaches the client. [Raw candidates](../packages/gateway-rust/docs/api-inventory.json).

| Candidates | Source disposition |
| --- | --- |
| `ALL /api/project`, `ALL /api/project/{}`, `ALL /api/projects`, `ALL /api/projects/{}` | Axum mounts one dispatcher per path shape. The inventory includes the specific methods and paths from their dispatch branches. [Current project](../packages/gateway-rust/src/routes/project.rs#L293) · [Projects collection](../packages/gateway-rust/src/routes/projects.rs#L510). |
| `ALL /api/sessions/{}/state`, `ALL /api/sessions/{}/{}` | The router serves state through its GET and PATCH arms. Its alternate state mount and session wildcard return the session route's 404 response. [Session router](../packages/gateway-rust/src/routes/sessions.rs#L130). |
| `ALL /api/live-view/{}/websockify`, `ALL /preview/{}/live/{}/websockify`, `ALL /preview/{}/devtools/{}/socket` | Upgrade handlers behind the browser view or DevTools grant. Their mounted contracts appear in the WebSocket inventory. [Rust upgrades](../packages/gateway-rust/src/runtime/ws_transport.rs#L190) · [TypeScript live view](../packages/gateway/src/server.ts#L1183). |
| `GET` and `DELETE /api/plugins/scan` | Rust retains the normal plugin lookup and deletion behavior for a plugin ID of `scan`. TypeScript only reserves the literal path for POST. [Rust dispatch](../packages/gateway-rust/src/routes/plugins.rs#L52) · [TypeScript plugin routes](../packages/gateway/src/routes/plugins.ts#L32). |
| `GET` and `POST` of `/api/consent/pending/approve`, `/api/consent/pending/approve-all`, and `/api/consent/pending/reject` | Explicit Axum registrations preserve dispatch for the `pending` ID and action because a static path takes precedence. The same handlers serve the existing authenticated parameterized routes. [Consent router](../packages/gateway-rust/src/routes/consent.rs#L240). |
| `GET` and `PUT /api/architecture` | The source file implements a draft architecture router. The composed application has no mount for it and the TypeScript route inventory has no architecture endpoint. [Draft router](../packages/gateway-rust/src/routes/architecture.rs#L17) · [Application router](../packages/gateway-rust/src/runtime/application.rs). |
| `GET /stall`, `POST /chat/completions`, `POST /v1/chat/completions`, `PUT /_matrix/client/v3/rooms/{}/send/m.reaction/{}` | Local test fixtures simulate a slow request, model completions, and a delayed Matrix acknowledgement. Matrix reaction sending is an outbound client operation. [Slow request fixture](../packages/gateway-rust/src/runtime/server.rs#L365) · [Provider fixtures](../packages/gateway-rust/src/routes/git_execution.rs#L2806), [chat fixture](../packages/gateway-rust/src/runtime/chat_application_tests.rs#L145) · [Matrix fixture](../packages/gateway-rust/src/routes/messenger/reactions.rs#L297). |

### Pre-stream history validation

The manager now validates the loaded provider history while retaining the session
lease, before returning an HTTP stream. Oversized or structurally invalid history
therefore fails admission instead of producing a later stream error. This is an
intentional provisional failure-order change in the candidate runtime; client
compatibility and Node differential evidence remain outstanding. The focused
manager regression checks that an oversized history releases the admission slot.
The route also checks the incoming user message together with loaded history
before sending headers. The web client source handles non-2xx responses as errors,
but this inspection is not a browser or Node differential test.
This does not reserve or persist a client message ID, and does not establish
replacement readiness.

### Native provider stream recovery

Native OpenAI-compatible and Copilot tool rounds share a budget of five retries
across transient HTTP and stream failures. A retryable stream failure rolls back
that attempt's text, thinking and provisional tool calls before the retry notice.
Reconnect replays the rollback, and Stop cancels the retry delay. When the last
attempt fails in the stream, the public error is `The provider kept failing after
5 retries.` The provider's raw error stays out of that response.

TypeScript already emits a text rollback after discarding a generation. Rust
includes optional thinking and provisional tool-call fields in that event so the
web client can discard those fragments after hydrating from a snapshot. Older
text-only rollback events still work. The native tool-policy suite passed all 28
tests with strict all-target Clippy in `01a26c1a-4ffe-7d52-8e90-5bac1e108add`.
The 35 web message-stream tests passed in `01a26c36-3a22-70c3-937e-e139ca1103f8`.
[TypeScript retry budget](../packages/gateway/src/providers/provider-retry.ts) ·
[TypeScript rollback](../packages/gateway/src/tools/agent-loop.ts) ·
[Native tool-policy tests](../packages/gateway-rust/tests/binary_tool_policy.rs) ·
[Web message-stream tests](../apps/web/src/lib/message-stream.test.ts).
