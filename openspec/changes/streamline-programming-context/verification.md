# Programming context and local recall

Measured on 30 December 2026 in the Rust checkout. These are local estimates of what Jait adds to a request. The improvements apply when the gateway runs this revision. No stored messages are migrated or deleted.

## Ordinary coding requests

The comparison uses the same shared instructions, project path, shell, model and permissions on both sides. The baseline uses the saved prompt assembly and model templates from before this change. Holding the shared instructions constant accounts for the difference from the earlier audit. A repeat run reproduced the same prompt sizes and digests for all 316 combinations of models, modes and tools on both sides. Each of the 22 ordinary coding cases with full project tools used fewer instruction tokens. The median reduction across those configurations was 37.6%, with a range of 19.7% to 47.3%.

| Jait instructions | Before | After | Reduction |
| --- | ---: | ---: | ---: |
| Codex, new external session | 3,584 | 2,223 | 38.0% |
| GPT-5, native | 8,675 | 5,451 | 37.2% |
| GPT-5.2, native | 8,675 | 5,135 | 40.8% |
| GPT-5 Codex, native | 6,429 | 3,456 | 46.2% |
| Llama via Ollama | 3,552 | 2,454 | 30.9% |

The table excludes tool definitions, custom instructions, user text, code, prior messages, optional System One instructions, skill bodies and tool results. System One is the optional model that can help select skills. The external figure applies to a fresh session. During development, another edit reduced the legacy external instructions. This table uses the shorter baseline from the matched comparison. Follow-ups normally reuse the session. The live chat registry selects the dedicated GPT-5.1 and GPT-5.2 instructions and reminders. Standalone callers retain the original registry order. Local backends keep priority.

With System One enabled and the decision tool available, Jait adds 145 or 146 estimated instruction tokens in these 22 cases. In a fresh Codex session the estimate then falls from 3,730 to 2,369 (36.5%). In native GPT-5 it falls from 8,821 to 5,597 (36.5%). The extra guidance is separate from the cost of actually asking the other model a question. The probe used synthetic settings without reading credentials or contacting either model.

When browser tools are absent, [local coding requests](specs/context-management/spec.md#scenario-a-local-model-without-a-browser) cost essentially the same as before. Llama on Ollama went from 2,210 to 2,208 tokens. The previous version omitted specific terminal, history and download guidance in that case. The new version keeps those rules while deferring the example interface. All 316 estimates were lower, but differences of two tokens are too small to treat as a meaningful saving.

Output requests have different costs. A Codex request to repair a GIF decoder stays at 2,223 tokens. Showing a chart takes 2,709. A file download takes 2,380. Asking for a chart, GIF and PDF together takes 3,380, compared with the previous 3,584. The ordinary coding reduction should not be applied to every turn. Download instructions now include one link example without repeating the rules for images and file placement.

In a separate example with 22 native tool definitions, the estimate fell from 7,851 to 5,434 tokens for 18 initially advertised tools. File patching became immediately available. Creating or checking a goal makes the other four permitted controls available. The navigation card is available through discovery. A chat with a goal starts with its permitted controls. The corresponding example with those controls costs 7,119 tokens. Adding the ordinary tool example to the GPT-5 estimate gives 16,526 before and 10,885 after, a 34.1% reduction. Actual tools depend on permissions. For example, adding the same 20,000 tokens of code and history to both requests would give 36,526 and 30,885 input tokens. That reduces this example’s saving to 15.4% of total input.

A continuous native coding turn with 20 provider requests used to include a reminder on the last 16. The same turn now has four. For GPT-5, the reminder text itself accounts for 11,968 estimated tokens before and 2,992 after. That is 8,976 fewer repeated tokens across the whole turn. Bounded and external sessions have different behavior. The starting figures above exclude these reminders.

After 40 warm-ups and 400 measured builds per case, median in-process instruction assembly went from 456.4 to 86.8 microseconds for native GPT-5 and from 37.8 to 7.4 microseconds for a fresh external Codex session. These timings cover string assembly on one machine. They exclude transport, inference, skill discovery and real project file reads. Billing depends on the provider, cache hits and the rest of each request. No live model was queried to estimate savings or answer quality.

## How this applies the Jait Bible

The changes address specific parts of the [Jait Bible](../../JAIT-BIBLE.md). The links below point into the Jait checkout.

- **[Spend effort where it will help](../../JAIT-BIBLE.md#spend-effort-where-it-will-help).** An [ordinary programming request](specs/context-management/spec.md#scenario-an-ordinary-programming-task) keeps coding and verification guidance. [Instruction assembly](../../../packages/gateway-rust/src/runtime/chat_instructions.rs) adds display details for the current request. The [native chat test](../../../packages/gateway-rust/tests/binary_thread_turns.rs) checks that those details disappear again on a follow-up.
- **[Respect limits and preserve continuity](../../JAIT-BIBLE.md#respect-limits-and-preserve-continuity).** [Long turns](specs/context-management/spec.md#scenario-a-continuous-turn-runs-for-twenty-requests) keep room for source and tool results. The [request budget test](../../../packages/gateway-rust/src/runtime/chat_settings.rs) checks what is removed first. [Turn tests](../../../packages/gateway-rust/src/runtime/chat_turn.rs) cover reminder timing, failed goal calls and disabled controls.
- **[Protect the person using Jait](../../JAIT-BIBLE.md#protect-the-person-using-jait).** A [coding request can include a private question](specs/context-management/spec.md#scenario-a-coding-request-includes-a-private-question). The [skill loader and recording test](../../../packages/gateway-rust/src/runtime/skills_mount.rs) check which requests can reach the separate ranking model. This also covers [manual skills](specs/context-management/spec.md#scenario-an-ordinary-question-matches-a-manual-workflow), including a check of the file when it is loaded.
- **[Learn without taking control away](../../JAIT-BIBLE.md#learn-without-taking-control-away).** To check [a change of mind](specs/context-management/spec.md#scenario-a-change-of-mind), [history search](../../../packages/gateway-rust/src/services/session_search.rs) returns dated excerpts. The [history tests](../../../packages/gateway-rust/tests/session_search_order.rs) cover corrections, source boundaries, long messages and preservation of originals.
- **[Continue the conversation across devices and agents](../../JAIT-BIBLE.md#continue-the-conversation-across-devices-and-agents).** For [unavailable voice sources](specs/context-management/spec.md#scenario-unavailable-voice-sources), the [voice tool list](../../../packages/gateway-rust/src/runtime/voice_assistant_ws/workspace.rs) omits those names and the [handler](../../../packages/gateway-rust/src/runtime/voice_assistant_ws/delegation_host.rs) explains the limitation. The [voice tests](../../../packages/gateway-rust/tests/binary_voice_assistant_ws.rs) exercise this path.

Live voice still cannot directly search saved memory or list projects, sessions or threads through those four lookups. Each source needs its own access checks before this can be enabled.

## Behavior to check

- A parser fix gets coding, verification, consent and recovery guidance. A request to fix a PDF parser or GIF decoder skips the optional display tutorial. A separate chart or GIF request in the same message still counts.
- Use only the original human request for presentation hints. Ignore attachment previews and automatic notifications. A reused external session checks current access. Native chat gives up optional examples before source, history or tool definitions.
- Review a native session's request composition for `toolCount` and, where applicable, `presentationGuidance`. The latter reports the selection reason and estimated contribution, with zero when omitted for space. These figures are included in the total. Neither field contains user text.
- An eligible twenty-request turn gets reminders on requests 5, 9, 13 and 17. Reminders stay out of saved history.
- A manual-only skill requires a leading `/id`. Automatic selection and worker pins cannot activate one. An external text-only question cannot invoke project skills. When a selected file exceeds its inline limit, the provider receives instructions to read the complete file through an authorized reader.
- For a personal question, use `session.search` with `userEvidence` enabled to get dated user excerpts and source identifiers. It returns five matches by default and at most ten, each up to 320 characters. Check the original and any later correction. Existing chat and project access rules still apply. Search prioritizes the current project, then other permitted results. Dates determine order within each group.

## What the local checks establish

The standalone comparison used the same embedded text for both the original and updated Rust prompt libraries. The 26 model names, four backend choices, five modes and two contexts produced 1,040 matching outputs. Only the live chat selection differed for the two intended minor versions on non-local backends.

The routing probe used 49 synthetic requests with both 25 bundled skills and 41 bundled plus project skills. No unrequested manual skill entered either shortlist. A Rust memory leak and a question about changing one's coding style followed different routes. Personal recall, isolated chats and fresh contexts skip the separate model used to rank skills.

A second set of 52 requests tested [questions about the developer](specs/context-management/spec.md#scenario-a-developer-asks-about-themselves) with the same two skill sets. All 33 personal or mixed requests in each set stayed out of secondary skill ranking. None of the 19 programming or project questions selected or shortlisted the history or memory skills. The [English and German matching rules](../../../packages/gateway-rust/src/services/thread_router/personal_recall.rs) recognize direct questions such as “What kind of programmer am I?” and “Wie würdest du mich beschreiben?”. Asking to debug a memory module or test code that quotes a question keeps those terms in their programming context. An explicit request to check saved memory alongside a code fix still counts.

The local rules recognize specific wording. They cannot guarantee that every personal question will be recognized. They govern skill ranking only. The main provider still receives the request and selected evidence. Other features, such as notifications, can have their own provider settings.

A separate SQLite check used 10,000 fictional messages with multiple owners, projects, roles and isolated chats. Ordinary results matched the previous query in 72 combinations. For a five-result topic search, median database time was 4.75 ms before and 4.77 ms after. A general profile query took 8.68 ms. Each query ran 30 times after five warm-ups. These in-memory figures exclude file access, application overhead and the model.

With fictional records, a question about changing one's mind found a later switch to trains before an earlier preference for flights. The general profile search also included the correction. A question about the user's editor found the editor record in English and German despite newer, unrelated questions. The German query “grüne Wände Büro” found the intended message. The search uses words and selected phrases. Asking about “the German capital” missed a record mentioning only Berlin. A missing match cannot establish that the user never said something. Voice no longer claims that unsupported lookups searched an account.

### Cost of choosing skills

For the same 49 short requests and 41 skills, 40 requests previously had at least one candidate for a separate ranking call. That fell to 27. The total number of candidate descriptions fell from 179 to 73. A candidate makes a call possible. Settings, permissions and the availability of the secondary model determine whether a call is made.

A timing check caught an extra scan across all skill domains for every privacy decision. The revised check runs only the history and memory rules for that decision. A cached keyword match can skip a broad scan without skipping privacy checks. All 98 routing examples produced the same results before and after that speed improvement.

| Local work in the skill selector | Before | After |
| --- | ---: | ---: |
| 49 short requests, local selection | 245 µs | 158 µs |
| Same requests, ranking simulated | 324 µs | 226 µs |
| Parser fix with 100 lines of Rust, local selection | 11.77 ms | 6.30 ms |
| Same code, ranking simulated | 16.18 ms | 12.16 ms |

The offline probe used optimized Rust libraries on one machine. It alternated old and new routing over 21 measured samples per example after four warm-ups. Short-request times are medians of the per-example medians. A microsecond (µs) is one thousandth of a millisecond (ms). The ranking simulation prepared candidates and used an empty ranking response. Adding a request to search previous chats after the code kept it out of that path. These figures exclude model calls, filesystem discovery, database work and loading the selected files.

## Rust checks

The full Rust test targets compiled with `check --tests`. All ten prompt library tests passed. The first successful focused run passed 152 library tests, six application tests and four session search tests. The privacy test used a recording fixture to confirm a normal coding request reached the separate skill selection model while private requests stayed out of it. The embedded prompt data check, strict OpenSpec validation and formatting checks passed. The offline checks used the installed Rust toolchain and local fixtures. The TypeScript gateway tests and production deployment were outside the verification scope.
