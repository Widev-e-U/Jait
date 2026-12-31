# Password entry checks

The [browser tests](../../../tests/e2e/rust-gateway-smoke.spec.ts) use a local form with a fake password. Chromium preserved leading and trailing spaces, kept the value out of the result, snapshot and submission review, and left the form unsubmitted until a separate click was approved. The tests passed on three consecutive runs.

The [inspector tests](../../../packages/gateway-rust/tooling/preview-inspect.test.mjs) cover ambiguous selectors, ordinary text, a field that changes type during focus and a page that copies the input into visible text. The password fill returns an acknowledgement without reading back the changed page.

Additional offline Chromium checks used a two-step React form and a form with two password fields. A stale document identity and a changed submission destination were rejected. A fresh approval worked once. No external account or real password was used.

The shared prompt reference check and the prompt library tests passed. The [live instructions](../../../packages/gateway-rust/src/runtime/chat_instructions.rs) adapt the reference only when building chat prompts. A password in the user's own message can remain in chat history.

## Gateway verification

The updated `check --tests` passed. The first incremental unit test build reached the terminal's 12 GiB memory threshold and timed out during compilation. The next batch used the project's default memory guard. It received queue exit 75 before compilation. A separate release test held `build-queue.lock` under process 3615128 at 08:40, 08:56 and 09:12 UTC. All three attempts expired in the queue before any test ran. Its work was left intact.

The [completed run](../../../.jait/artifacts/gateway-rust/cargo-runs/run-bW51yi/validation.log) passed all 41 focused gateway tests. These cover live chat guidance, password masking in provider events, approvals, history and audits, and the managed browser's response when the user takes control or the old browser ID is reused. The browser bridge and the web tests for activity cards and private results also passed.
