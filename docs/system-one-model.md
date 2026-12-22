# System One Model

Settings → API configuration → **System One Model** points at any model the account configures. The `SYSTEM_ONE_*` fields are preferred:

| Field | Purpose |
| --- | --- |
| `SYSTEM_ONE_BASE_URL` | OpenAI-compatible base URL (e.g. `https://api.openai.com/v1` or `http://localhost:11434/v1`). When set, requests go to `<base>/chat/completions`. |
| `SYSTEM_ONE_API_KEY` | Bearer token. Optional for keyless local endpoints. |
| `SYSTEM_ONE_MODEL` | Model id sent with each request. |
| `SYSTEM_ONE_TIMEOUT_MS` | Per-request timeout (capped at 120s; defaults to 20s for generic endpoints, 1.5s for TypeSafe). |

The legacy TypeSafe Jev fields (`JEV_API_KEY`, `JEV_MODEL`, default `jev-latest`) keep working for existing accounts and are used when no generic base URL is set. System One is per-user and opt-in; clearing the key (and base URL) disables automatic requests on subsequent turns. No database migration is required.

The Jait provider's own reasoning model is called the **System Two Model**; it stays responsible for generation. Configure its named backends in the System Two Model section of Settings.

Configured accounts use System One for:

- Tool discovery and initial tool selection in web chat, Jait threads, and channels.
- Ordering available skills in prompt context (all enabled skills remain available).
- Reranking retrieved, scope-filtered chat memories before the existing five-memory injection limit.
- Advisory recovery selection when the existing investigation-progress guard fires. It cannot override loop limits, permissions, or completion evidence.
- `decision.evaluate`, advertised in native and external chat prompts. It batches bounded choices, scores against ordered levels, and yes/no probabilities.
- Optional descriptive targets for `browser.click`, which select and click a visible control in one tool call.

With no `SYSTEM_ONE_BASE_URL`, requests go to `https://api.typesafe.ai/v1/systemone`, following the [TypeSafe API contract](https://docs.typesafe.ai/introduction/quickstart). Otherwise they go to the configured OpenAI-compatible chat/completions endpoint with a JSON-object response format. Candidate descriptions, selected memory/skill text, and relevant request context are sent to the configured endpoint; credentials and unrelated session history are not included in the state. Tool visibility and disabled-tool filtering happen before semantic selection; channel allowlists still constrain exposed tools.

Automatic ranking considers at most 48 candidates, starting with local lexical matches. It preserves the original behavior on errors, malformed results, cancellation, or a 1.5-second timeout. A 15-second per-credential circuit breaker avoids repeatedly waiting for an unavailable service. Bounded 30-second caches are isolated by credential and full request. `decision.evaluate` reports failure explicitly so the calling model can reason normally.

This is a ranking/decision integration, not a prompt rewriting or text generation service. Memory scope, user instructions, permission checks, and execution authority stay with Jait. External coding agents use the prompt guidance and MCP discovery; Jait does not alter their internal provider loops.

## Saved-agent self-checks (TypeScript gateway)

At startup and every 30 minutes, each unpaused agent reviews its active work, recent progress, assigned milestones, and direct requests. The review can recommend continuing, changing approach, asking for clarification, checking for a user update, or waiting. For a failed run, the review includes the last progress note alongside the error so the agent can check for existing results before repeating work. A live run or pending recovery prevents duplicate work. A historical blocked delivery with a finished thread and no pending retry does not prevent a new assignment.

The review reads the agent’s most recent messages and replies in the team room. Routine checks stay private. When the agent has work to do, the gateway starts a private thread for that agent without posting an assignment or creating a team delivery. The agent can still share a new result, blocker or question when a teammate needs to act. Failure notices go to the agent’s direct chat.

An agent with adaptive rules and an active team goal can review a work source even without a personal milestone. The agent follows its saved role and assignment to choose the source, project and identity. For example, a software team can use Git and its assigned issue board while an editorial team checks a publishing calendar. The scheduler has no default board or repository.

The worker checks unfinished work first. When the assignment allows it to select work, the worker refreshes the source after each verified item or handoff, confirms ownership and takes the highest-priority eligible item in the same thread. It asks its manager about unclear ownership and reports blockers that need action once. These are instructions to the worker. The scheduler does not claim tickets or grant additional tools.

When a team assignment ends with an explicit result or verification from the worker, the scheduler can reassess that agent immediately. It checks the same room and goal revision, respects pauses, active work and pending direct requests, and skips restricted handoffs. A private self-check, an automatic summary, a question or a blocked outcome cannot trigger this follow-up. The regular timer still runs.

Self-checks can also be triggered manually on demand for one agent (`POST /api/persona-agents/:id/self-check`) or all unpaused agents (`POST /api/persona-agents/self-check`) from the Agents page or an agent’s Tasks & runs panel. Manual checks bypass startup duplicate suppression while preserving halt, pause, busy, ownership, and permission checks.

Unrelated conversation cannot push work out of view during a decision. A restart checks for dispatches in the last 30 minutes. Regular checks use the time the review cycle began, so a slow answer cannot suppress the next cycle. Team work uses the current profile’s provider and model. If the provider confirms that a saved session has expired, the gateway verifies the new session’s supervised mode before sending the work.

Background reviews allow 60 seconds per agent and reserve the last 20 seconds for the agent’s assigned model. System One requests default to 20 seconds. `SYSTEM_ONE_TIMEOUT_MS` overrides that default up to the remaining System One budget. After a timeout, connection failure or shared cooldown, the scheduler waits 15 seconds and retries once if at least 1.5 seconds (or the configured shorter timeout) will remain. The retry uses only the remaining System One budget, about 5 seconds after a default timeout.

If System One is disabled, fails, or returns an invalid choice, the review uses the agent’s assigned provider and model. The scheduler refreshes the assignment and settings before retrying or switching providers. A successful fallback produces no failure notice. Stopping checks cancels the wait and prevents further attempts.

## Browser clicks (TypeScript gateway)

`browser.click` accepts either the existing `selector` or a `target` describing one control, such as `Open Settings`. Target mode requires a configured System One endpoint and the complete visible control label in the description. It checks up to 31 matching visible controls, rejects ambiguity, and asks the model to confirm the remaining match or abstain. Invalid or uncertain decisions, a changed page or target, and ambiguous selectors stop the click. It scans the main document; controls in frames or shadow roots may need the existing browser inspection and selector tools. Use page inspection and an explicit selector when the label is unknown or cannot be resolved. The model does not generate selectors, grant permission, or verify that a larger browser task succeeded.

The existing `browser.click` policy and browser control checks apply. Target mode is suppressed in secret-safe sessions and stops before dispatch if browser control is revoked. The page URL, page body, form values, and unrelated controls are not sent to System One; the target description and matching control labels and roles are sent to the configured endpoint. They may still contain private information, and the target should not include credentials. The decision has a three-second limit; if it fails or times out, use an explicit selector. Selector-based clicks work without System One.

A saved browser workflow may use `target` instead of `selector` for each click step. The main model supplies the explicit sequence, and the workflow runner executes each step through its normal tool and consent checks. It stops on failures; a partially completed workflow should be inspected before retrying. System One resolves each target, rather than generating the plan or independently deciding whether the overall task succeeded.

Cursor movement uses an in-page transition instead of ten serial mouse and overlay updates. This removes the intentional animation delay from clicks while keeping the visible cursor. End-to-end speed depends on the model endpoint, page, and browser driver.

## Chat goal monitoring (TypeScript gateway)

`loop.check` automatically calls the configured System One model to review progress against the previous checkpoint. Completion additionally needs a positive decision with at least 0.8 reported confidence for each acceptance criterion and its corresponding evidence entry. Missing or uncertain evidence rejects completion and returns a concrete verification message. The verdict, model, reviewed revision, criterion results and timestamp are saved in chat metadata and returned by `loop.status`.

This reviews **agent-reported evidence**; it does not independently rerun tests or establish that an artifact exists. A model confidence value is not a calibrated guarantee. The existing requirement for one nonblank evidence entry per criterion remains. No System One configuration preserves that existing behavior and records monitoring as disabled.

Reviews have a five-second deadline and the decision API's 24,000-character state limit. Failure, oversized input or malformed decisions leave continuation active without accepting completion. Explicit user cancellation still pauses the loop. Verified completion records progress and instructs the assistant to present the result through `user.ask`; it does not end automatic continuation on its own. Pauses, changed goals and concurrent checkpoints invalidate in-flight reviews. Waiting for user input needs no model call, but requires a real pending blocking `user.ask` Q&A request in this chat. Existing consent and assessment scope checks remain authoritative.

Only goal text, criteria, the previous summary/evidence and the proposed checkpoint are sent to the configured endpoint. Configured credential values, URL credentials and bearer tokens are scrubbed; unrelated history and raw tool logs are excluded. Checkpoints must still avoid sensitive evidence: pattern redaction cannot recognize every secret or private asset name. Local storage does not mean local model processing.

Stalled checkpoints and turns without a checkpoint remain diagnostic counters and do not stop continuation. Fifty turns since goal creation/explicit resume pause automatic continuation. Explicit resume renews the budget; answering a pending question does not. A completion checkpoint on the final budgeted turn does not bypass the turn limit. These limits bound continuation even with System One disabled. They do not bound work inside a single provider turn, which retains its existing limits. Rust gateway parity for this monitor is not implemented.

## Auto in the chat provider picker

Choose **Auto** in an ordinary chat to let System One choose a provider and model for each request. Configure System One under **Settings → API configuration** first. For daily benchmarks, enter `ARTIFICIAL_ANALYSIS_API_KEY` under **Auto model selection**. You can get a key through the [Artificial Analysis Data API](https://artificialanalysis.ai/data-api/docs).

The TypeScript gateway sends the task text and candidate descriptions to the configured System One endpoint. The selected provider receives the work. [Artificial Analysis](https://artificialanalysis.ai/) receives only authenticated requests for its public model catalog. The gateway compares Intelligence Index scores and the cost per task measured on that benchmark. Actual charges can differ, especially on local models and subscriptions. Unmatched models remain eligible with unknown scores.

The first Auto request loads the catalog. The gateway caches the complete result in memory by credential for 24 hours. If a refresh fails, it retries after five minutes and can use the previous result for up to seven days. Without a usable catalog, System One can still compare model names and any provider pricing. If System One is unconfigured or fails to choose between candidates, select a provider manually or retry.

Auto considers models advertised by accessible providers for the chat’s device and Jait backends. Provider catalog limits still apply. The swarm coordinator, restricted helpers and remote subagent tasks use the built-in execution path. Jait evaluates unpinned worker tasks separately and stores a concrete choice for each thread. Explicit selections remain in effect. Subagents launched internally by an external CLI follow that CLI’s own settings.

The existing chat provider field stores `auto`. No database migration or new client endpoint is required.
