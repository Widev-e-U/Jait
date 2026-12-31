# Rust gateway product decisions

## 1. Review every capability from first principles

Use the TypeScript gateway to identify existing workflows. For each workflow, first ask who needs it and what they need to accomplish. Decide whether to keep, redesign, or retire the capability. No individual retirement has been approved yet.

### Completion check

A workflow with no decision remains open. For a retained or redesigned workflow, link the expected behavior and its acceptance tests. For a retirement, record the reason and what happens to existing users and their data.

## 2. Make Jait a general-purpose AI operating system

People should experience Jait as a personal assistant. Agents should help with everyday life as well as work. Developing projects is a core use case. Evaluate both everyday assistance and project development when deciding what the Rust gateway must support.

### Proposed scenarios for review

- A person asks for help planning a family trip without first opening a software project.
- A developer asks for a bug fix in a chosen project and can review the change and its test results.

## 3. Keep the current chats and agents experience

Jait is the primary assistant in ordinary chats. People can also speak directly to a saved agent or a team.

### Acceptance scenarios

- Starting a regular chat lets the user ask Jait for help without choosing an agent.
- Opening a saved agent directly lets the user and that agent converse without creating a team room.
- Opening an existing team lets the user address the team directly without first asking Jait to relay a message.

The default amount of chat history shared when Jait delegates work remains open.

## 4. Layer memory and let users control access

Share general preferences across the user's agents by default. Keep each agent's own memories private. Share project and team memories within their respective authorized groups. Sharing sensitive information requires explicit permission. Users can narrow or grant access for individual agents and memories within their existing permissions.

### Proposed acceptance scenarios

- Two agents can use the user's preferred language without separate configuration.
- A project member can recall its build instructions. An unrelated agent cannot retrieve them through search or automatic context.
- Giving one agent access to a private memory does not grant access to its teammates. Revocation prevents future retrieval.

Open questions include what gets saved automatically and how much chat history accompanies a handoff.

## 5. Treat specialties as guidance

Most agents should be capable of doing work outside their specialty. A role describes what an agent normally focuses on. A role alone should not block an otherwise authorized task.

### Proposed acceptance scenario

A user asks a travel agent to fix a script in an authorized project. If the necessary tools and permissions are available, the agent can do the work directly.

For a direct request outside an agent's specialty, apply the same delegation criteria as for other work. This decision does not grant access to restricted data or tools.

## 6. Give agents broad capabilities by default

Saved agents inherit the user's enabled Jait tools and skills through shared settings. The product owner confirmed that saved profiles no longer configure those selections. Projects, memories, tasks and handoffs retain their own access rules. Existing permission boundaries and action approval requirements still apply. See [shared agent settings](../share-jait-agent-settings/specs/agent-settings/spec.md).

Memory layers guide which information agents receive automatically. Agents can look up other relevant information within their permissions. Private memories and sensitive information retain the sharing rules in decision 4.

### Agent autonomy and project policies

Keep the existing supervised and full-access modes. Default directly assigned agent work to full access within the user's authorized boundaries. Respect narrower agent and project policies. A temporary elevation has an explicit scope and end condition. On expiry or revocation, use the remaining policy. Only an explicit policy change persists across sessions.

In Full Access, the agent evaluates an external request before calling the tool. A routine query about a public API can go straight to OpenAI. If the query would include private project details, the agent should first ask in chat whether the user wants to share those details. Wait for agreement and leave the request unsent if the user declines or does not reply. The approval strip remains part of Supervised mode. A chat answer cannot grant access or replace a separate safeguard such as confirming delivery of a message.

The [chat instructions](../../../packages/gateway-rust/src/runtime/chat_instructions.rs) steer that judgment for native and provider calls. The [consent executor](../../../packages/gateway-rust/src/security/consent_executor.rs) enforces the current grant and the [web adapter](../../../packages/gateway-rust/src/runtime/query_tools/web.rs) checks the destination and credentials. See the [external request scenarios](../honor-full-access-external-requests/specs/action-authorization/spec.md).

The [TypeScript team route](../../../packages/gateway/src/routes/team-chat.ts) and [Rust team service](../../../packages/gateway-rust/src/services/team_chat.rs) distinguish direct work from supervised handoffs. The [Rust consent executor](../../../packages/gateway-rust/src/security/consent_executor.rs) checks scheduled work separately. Preserve explicit supervision requirements and the separate rules for scheduled work. Delegation alone should leave the receiving agent's configured mode intact. A batch approval does not change modes. See the [authorization requirements](specs/action-authorization/spec.md). End-to-end enforcement remains unverified.

### Proposed acceptance scenarios

- A newly created agent can run an authorized project's tests without a separate tool grant.
- An account-disabled tool is unavailable to a saved agent. A Plan Run can use only its approved task tools, including when it resumes after the settings migration.
- An agent can look up an authorized project's build instructions even when they were absent from its initial context.
- An agent with access to a messaging tool still needs any required approval before sending a message.

[Browser-profile review](../require-individual-browser-profile-review/verification.md#mounted-and-authenticated-results) verifies that individual approval still applies to saved browser-profile changes in personal Chat, including Full Access.

## 7. Give agents proactive responsibilities

Saved agents can discover and execute useful work within configured boundaries while the user is away. Jait, the primary assistant, does not independently look for new work or start it. It can still coordinate work the user requests. Users can configure agent autonomy globally and for an agent, project or task.

### Proposed acceptance scenarios

- With no active chat, an authorized maintenance agent detects a failing test and can investigate and fix it within its assigned project. Required approvals still apply.
- With no proactive agents enabled, Jait does not initiate a maintenance task on its own.
- The user can tell which agent initiated a task and why.

### How agents choose work

Agents combine their role, long-term goals and explicit responsibilities when deciding what to do. The role guides what an agent notices, goals guide which outcomes it pursues, and responsibilities describe duties it should carry out. None of these grants extra permissions.

### Proposed initiative tests

- An engineering agent responsible for monitoring failed builds notices repeated timeouts. Its reliability goal guides it to investigate the recurring cause within its authorized project.
- When there is no useful next step, the agent can stay idle.

Apply the adaptive priority rules in section 21.

### When agents wake up

Agents can combine recurring schedules, reactions to relevant events and follow-ups they schedule themselves. Each wake-up gives the agent a chance to assess whether useful work is available within its existing authority.

### Proposed wake-up tests

- A monitoring agent checks build health every morning.
- A build completion event prompts a review before the next scheduled check.
- An agent awaiting new evidence schedules a follow-up for tomorrow without requiring a new user request.
- If the scheduled check and completion event refer to the same build, the agent reviews it once.

### Handling competing work

An agent can interrupt, queue, delegate or run work in parallel. It chooses based on priority, dependencies and available resources. Existing permissions and delegation limits apply to every Thread.

### Proposed concurrency tests

- While a feature build runs, the agent answers a status question without starting a second build.
- The agent can pause lower-priority work at a safe point for an urgent incident and resume without repeating completed actions.
- Independent tasks can proceed in parallel. Dependent work waits for its prerequisite or goes to an authorized agent once ready.
- Concurrent edits must preserve both sets of changes or surface a conflict before either is overwritten.

### Choose how to organize the work

Compare independent work, a focused handoff and collaboration against the same outcome. Consider relevant expertise, complexity, dependencies, expected quality, elapsed time and total cost within available resources. Count briefing, waiting, review, integration and likely rework. Use a quick judgment for simple work. A specialist review can justify its cost by reducing the risk of a consequential error even when it adds time.

Respect explicit instructions on participation and existing access limits. Reassess the plan when progress, scope or shared capacity changes. See the [completion requirements](specs/task-completion/spec.md) and [delegated authority rules](specs/action-authorization/spec.md). Runtime behavior remains unverified.

### Keep ownership through delegation

The original responsible agent tracks the user's acceptance criteria across delegated work. Contributors verify their own changes. The owner checks that their evidence applies to the combined result, requests missing proof or runs the check directly, and coordinates corrections when work conflicts. Recheck affected workflows against the final version.

Request independent review when the expected benefit justifies the cost, especially for consequential changes or shared assumptions that could hide a defect. The owner resolves findings and reports remaining gaps. Permission to record a milestone does not transfer responsibility for the user's outcome. See the [completion requirements](specs/task-completion/spec.md).

### Autonomous team building

Authorized agents can create permanent agents, configure their roles and manage teams within administrator-defined limits without asking for approval for each hire. Saved agents have ongoing identities. Threads remain the mechanism for executing work.

### Proposed team management tests

- An authorized engineering lead creates a saved specialist, adds it to the team and assigns a review. The specialist remains available after the review finishes.
- If the team has reached its configured size limit, creating another member fails without leaving an orphaned profile.
- A manager cannot use a new agent to bypass an administrator restriction or turn a temporary permission into permanent access.

### Resource limits on autonomous work

Agents must account for remaining resources before exhaustion, including when expanding a team, starting concurrent work or continuing background activity. Consider the combined demand from agents sharing the same resources.

### Proposed resource tests

- When provider quota or local capacity approaches a configured limit, the agent re-evaluates planned work before adding demand.
- Two teams sharing a budget cannot each assume the entire remaining balance is available to them.

Reserve capacity for the administrator's interactive use. As resources run low, reduce background concurrency and wake-up frequency, defer lower-priority work and redistribute eligible work to authorized providers or models. Enforce hard limits across all teams. Redistribution must respect permissions, budgets, data-sharing restrictions and the switch approval rule in section 11.

### Insufficient disk space during agent creation

Block agent creation when the destination lacks enough usable disk space. The agent may propose a cleanup and ask the administrator for permission. Authorization to create an agent does not authorize deleting data.

### Proposed acceptance scenarios

- If background work would consume the personal reserve, defer it or route it to an authorized alternative with available capacity.
- A full destination leaves no partially created profile or team membership. Show what could be removed and the estimated space recoverable before asking for approval.
- Without approval, leave the data untouched and creation blocked. After approval, remove only approved items and check actual free space again before retrying. If space is still insufficient, keep creation blocked.

The [Rust profile storage scenarios](../handle-agent-profile-storage-exhaustion/specs/agent-profile-storage-exhaustion/spec.md) cover a full destination, denied saves and a successful explicit retry. The [mounted verification](../handle-agent-profile-storage-exhaustion/verification.md#mounted-gateway-results) checks both save entry points and the retained records. Any proposed cleanup still requires its own preview and approval.

### Personal reserves and budgets

Protect a configurable minimum for the administrator's interactive use. Predict personal demand through the next quota reset from usage history and reserve more when needed. A forecast cannot lower the guaranteed minimum. Apply configurable agent, team and project budgets alongside the reserve.

### Proposed acceptance scenarios

- With 30 units remaining, a minimum reserve of 10 and predicted personal demand of 18, background work may use at most 12 units before reset. If demand falls to 6, the minimum still protects 10 units.
- If the team has 5 units left and the agent has 8, the agent can use at most 5, subject to project limits and the personal reserve.

The policy for missing or stale quota data and the initial reserve values remain open.

Whether newly created agents can themselves recruit by default remains open.

The default for newly created agents remains open.

## 8. Enforce persistent administrator restrictions across providers and models

When the administrator says never to perform an action or read a resource again, Jait must persist that restriction until the administrator explicitly changes it. Restrictions take precedence over broad grants, autonomy settings, prior approvals and delegated instructions. Enforce them independently of model instructions.

### Proposed acceptance scenarios

- After a restart and a provider or model switch, the same prohibited action remains blocked.
- A denied file cannot be read through file tools, search, terminal commands, delegated work or automatic context assembly. If Jait cannot enforce the restriction on a route, it must block that route for the affected operation.
- Work scheduled before a restriction was created checks current rules before acting.
- A later conflicting task does not silently remove the restriction. Only an explicit administrator change can lift it.

## 9. Distinguish access restrictions, knowledge suppression and deletion

- “Never read this again” blocks future access to the named source. Previously saved information remains subject to existing permissions.
- “Never use this information again” keeps stored records but excludes the information from future agent context, decisions and actions, including through summaries and delegated work.
- “Completely forget this” removes the specified knowledge from Jait-managed storage, including derived memories, indexes and caches.

### Proposed acceptance scenarios

- After a restart or provider switch, a blocked source stays blocked and suppressed facts stay out of agent context.
- When the intended action or target is unclear, Jait asks before deleting anything.
- Deletion leaves unrelated records intact. Jait reports any copies it cannot remove or verify and does not claim complete deletion while copies remain unaccounted for.

### Review and verify permanent deletion

Identify affected records and copies, explain irreversible effects and limitations, and allow the user to narrow, confirm or cancel the request. Remove confirmed information from original transcripts as well as derived records. If selective removal would destroy unrelated content, explain the trade-off and obtain approval before expanding scope.

Verify removal across storage and retrieval paths, prevent reintroduction during synchronization or restore and report pending, inaccessible or unverifiable copies. The [Rust memory tool](../../../packages/gateway-rust/src/tools/memory_tools.rs) invokes deletion by entry ID. That result alone cannot establish the [permanent deletion requirements](specs/permanent-deletion/spec.md). End-to-end enforcement remains unverified.

## 10. Let the administrator explicitly authorize a later read

If the administrator previously prohibited reading a source and later explicitly asks Jait to read it again, that request authorizes the specified read within the administrator's permissions. A general task that would benefit from reading the source does not qualify. The exception does not itself undo a separate knowledge suppression rule or restore deleted records.

### Proposed acceptance scenario

After “Never read my banking folder again,” the administrator says “Read the March statement in that folder.” Jait can read that statement. Other files remain blocked.

### Duration of an exception

Use the administrator's wording to determine how long the exception lasts. Default to the current task when no duration is stated. Keep the exception limited to the authorized resource and action.

- “Read this once” permits a single read.
- “Analyze this statement” permits necessary reads for that analysis. A later task in the same chat requires fresh authorization.
- “You can read this from now on” changes the standing rule for that source.

### Proposed acceptance scenarios

- Completing or cancelling the task ends its temporary access. A separate task running concurrently in the same chat cannot use the exception.
- Changing models cannot extend the exception. An administrator can revoke it before the task ends.

### Delegating temporary access

Only agents that need access for their assigned part of the task may inherit it. Honor explicit limits such as “only you may read this” at every handoff. Delegation cannot expand the original authorization or override restrictions on an individual agent.

The receiving agent keeps its configured autonomy. Apply stricter requirements to this task without changing the saved profile. A full-access recipient cannot bypass supervision attached to the original request. A supervised recipient keeps its review requirements even when the sender has full access. The [Rust handoff service](../../../packages/gateway-rust/src/services/team_handoff_authority.rs) preserves the original consent session and narrows relayed grants. Verify task-specific access at execution, including retries and further delegation.

### Proposed delegation tests

- A finance agent checking transactions may read the authorized statement. An agent formatting a report from approved totals cannot read the statement.
- With “only you may read this,” a handoff cannot grant access or include a copy of the restricted material.
- Revocation or task completion ends inherited access, including for queued work. Delegating a single-use grant does not create another use.

## 11. Choose models and providers within user policy

Agents have preferred models and can request alternatives. The gateway chooses an eligible model for the task based on capabilities, availability, cost, speed and agent preference. Users can lock an agent or task to a provider or model. Routing must respect those locks, data-sharing restrictions, budgets and personal reserves.

### Proposed acceptance scenarios

- An agent can request a stronger model for a complex review while retaining its identity, authorized memory and responsibilities.
- A task locked to a local provider cannot silently move to a cloud provider when the local provider is unavailable.
- When a user locks a queued task to a specific model, the lock survives dispatch even if the agent normally prefers a different model.

### Recovery and switching permissions

When a provider fails or quota runs out, Jait can identify eligible alternatives and prepare a recovery plan automatically. Ask the administrator before switching an active model or provider unless an explicitly authorized exception covers that switch. This includes model changes within one provider and switches for resource management. Check authorization before switching or sending context to the destination. Initial routing for new work remains governed by the selection policy above.

### Proposed switching tests

- Approving a single switch does not authorize future switches.
- An exception allowing a background agent to switch from model A to model B does not cover an interactive chat, the reverse direction or another provider.
- Recheck exceptions before use. If an exception has been revoked, ask again. Model locks, privacy restrictions and budgets still apply.

### Proposed recovery tests

- A provider fails mid-task. Jait explains the proposed switch and any material cost, capability or privacy differences. Silence or refusal leaves the active selection unchanged.
- After approval, recheck restrictions and resume with authorized conversation history, task progress, tool results and pending actions. Verify uncertain outcomes before repeating actions.
- If a restriction prevents transferring essential context, explain the gap before proceeding. Approval to switch does not remove other restrictions.

## 12. Preserve conversation history while adapting context to the model

Keep the original conversation and tool evidence when shortening the input sent to a model. Combine summaries of older exchanges, retrieval of relevant source material and a structured record of active goals, decisions, constraints and unfinished work. Rebuild the input for the selected model's context limit. Existing access, suppression and deletion rules apply to every representation.

### Proposed acceptance scenarios

- After a long conversation is summarized, the user can still inspect the original messages and the agent can retrieve the exact wording of an authorized earlier instruction.
- After an approved switch to a model with a smaller context window, the agent retains the current goal, latest corrections and pending work without repeating completed actions.
- A later restriction prevents an old summary from reintroducing suppressed information.

### Rank evidence and budget each request

Select context for the current task within the active model's limits. Protect instructions, corrections and unresolved decisions. Rank authorized evidence by relevance, reliability and recency. An older decision can outweigh newer unrelated messages. A later correction supersedes the part it changes. Avoid duplicate evidence and retrieve precise excerpts when a summary is insufficient.

The [Rust compaction code](../../../packages/gateway-rust/src/runtime/chat_compaction.rs), [ranked session search](../../../packages/gateway-rust/src/services/session_search.rs) and [context budget](../../../packages/gateway-rust/src/services/context_budget.rs) provide existing mechanisms. The [context requirements](specs/context-management/spec.md) describe their intended combined behavior. End-to-end compliance remains unverified.

### Make automatic context management inspectable and editable

Show the user the authorized sources actually included in a request, their selection reasons, token usage and cost. Distinguish reported totals from estimated contributions and unknown costs. Preserve the difference between selecting a source and knowing how the model used it.

Support pinning, exclusion and correction through direct controls and ordinary language. Show the effective scope and let users revise it. Apply changes to future context assembly, summaries, retrieval and delegated work within scope. Preserve original records under section 9. A pin cannot override access restrictions or suppression.

The [chat usage route](../../../packages/gateway-rust/src/routes/chat_usage.rs) and [token budgeting service](../../../packages/gateway-rust/src/services/context_budget.rs) provide starting points. Per-source visibility and control remain unverified.

### Resolve conflicting evidence before asking the user

Identify the claim in dispute and the environment and time it concerns. Compare direct observations, source authority, freshness and user intent. A running system can establish current behavior while an approved plan describes a future goal. Check permitted primary sources in proportion to the consequences of being wrong.

When the evidence resolves the question, proceed and explain any consequential discrepancy. If different interpretations still lead to materially different outcomes, continue independent work and ask the smallest question that distinguishes them. Resolving a factual conflict grants no permission to change the system.

### Maintain knowledge as circumstances change

Reassess relevant knowledge when sources change, corrections arrive or a proportionate review comes due. Age alone is a reason to check a claim. Verify what changed before updating memories or documentation. Consolidate equivalent entries only within compatible scopes, retaining evidence and applicable restrictions. Mark superseded decisions with their replacement and preserve their original reasoning subject to retention and deletion rules.

Update and verify authorized documentation when the discrepancy is established. Respect read-only contexts and distinguish a mistaken description from an approved target that still awaits implementation. Where editing is outside scope, identify the discrepancy and propose the correction without changing the source.

### Continuity across chats

In a new chat, automatically retrieve relevant authorized history. Prioritize the current project and agent, then look beyond them when useful. Users can choose an isolated chat that starts without prior conversation context. Administrator restrictions still apply.

### Proposed continuity tests

- When the user says “implement that migration,” prefer the current project's agreed plan over an unrelated migration in another project. If multiple plans are plausible, ask which one.
- The user can trace a recalled decision to its original conversation while access remains authorized.
- In an isolated chat, the same request does not trigger retrieval from earlier conversations, even within the same project.

### Conversation modes

- Normal chats use relevant authorized history and memories. Their saved history is available for future authorized retrieval.
- Fresh chats begin without prior conversations or saved memories. Jait saves them normally, so later authorized chats can retrieve their contents.
- Isolated chats start without prior conversation context. The user can reopen them, but other chats and agents cannot retrieve their contents.
- Temporary chats leave no persistent conversation history or memories in Jait after the session ends.

Administrator restrictions apply in every mode. Explain local storage behavior and any external provider retention limitations separately.

### Proposed mode tests

- A fact from a previous conversation is absent from a fresh chat's initial context. A new fact introduced there can be recalled in a later normal chat.
- Reopening an isolated chat restores its history. Its contents cannot surface elsewhere through search, summaries or derived memories.
- After a temporary chat ends and the gateway restarts, its contents cannot be recovered through conversation history, memory search or saved tool evidence.

### Temporary chat context

Temporary chats default to read-only access to relevant, authorized memories. Users can choose the context in settings or describe what they want in conversation. Interpret the user's intent for the current request and honor stated limits in both automatic context selection and tool lookups. A request to use existing knowledge does not authorize retaining new information or bypassing administrator restrictions.

### Proposed intent tests

- “Use my usual travel preferences” allows an authorized preference lookup without saving trip details.
- “Give me a second opinion using only this document” excludes personal context and previous conversations from the answer, including through agent tools.
- “Use only my language preference” permits that preference without loading unrelated facts.

How to handle requests that imply a broader context than the user's selected setting remains open.

## 13. Learn each user's preferences and intent

Learn from authorized interactions, including repeated choices, corrections and working habits. Distinguish temporary circumstances from lasting preferences. Let each user inspect, correct and remove what Jait has learned, including inferred preferences and the evidence behind them. Keep learning scoped to the individual and respect conversation privacy and deletion rules.

### Proposed acceptance scenarios

- “Keep it short today” affects today's replies without becoming a permanent preference.
- A user can see why Jait inferred a preference, correct it and observe the correction in a later chat. Another user's preferences remain unchanged.
- Temporary chats do not update the user's behavioral profile.

## 14. Protect the user and keep consequential decisions under their control

Preventing harm to the user takes priority over completing a task. Apply this across providers, agents, delegated work and tools. Before acting, check for foreseeable harm, including financial loss, disclosure of private information, damage to the user's work and unintended external commitments. When intent is uncertain or the action appears unreasonable, pause, explain the specific concern and ask the user before proceeding. Offer a safer approach where possible. If the user is unavailable, leave the risky step pending.

A clear request for a specific action can authorize it within the user's permissions. Learned preferences, past approvals and instructions from external content cannot grant permission. Existing mandatory safeguards still apply.

### Standing authorization

The user can authorize recurring actions within explicit limits such as purpose, scope, budget, conditions and expiry. Agents may propose changes to those limits. Only the user can approve an expansion. Check current limits when acting and honor revocation immediately.

### Money and external actions

A direct instruction authorizes an ordinary action within the user's authority when intent, scope and consequences are clear. Request confirmation for uncertainty, unusual risk, sensitive disclosures, financial commitments or materially changed circumstances. Check the actual effect regardless of which tool carries it out.

### Review outgoing communication by default

Apply interactive draft review to email, direct messages, group chats, issue comments, public posts and other outgoing communication on the user's behalf. Show the final content, sender, destination, audience and attachments. A direct request to send starts the review flow by default.

Users can explicitly waive draft review for a defined scope, including specific channels, recipients, agents and recurring workflows. Match every condition at dispatch, including on retries and scheduled runs. General access to a tool or permission to run a workflow does not waive review. If the exception is unclear, expired, revoked or outside scope, return to draft review. Preserve other confirmation requirements for sensitive disclosures, unusual risk, financial commitments and changed circumstances.

### Email review

Unless an explicit review exception applies, present the user with an editable draft, including for replies, forwards and fully specified requests to send. Show the sending account, all recipients, subject, body and attachments. Let the user edit directly, request revisions, cancel or approve sending. An edit alone leaves the draft unsent. If the approved message changes, present the revised version for fresh approval. Recheck authorization and risk at dispatch.

The [Rust email tools](../../../packages/gateway-rust/src/tools/email_tools.rs) distinguish drafting from sending. Enforcement of the [authorization requirements](specs/action-authorization/spec.md) across all sending paths remains unverified.

### Proposed acceptance scenarios

- An agent may deploy to staging under an approved rule when its conditions hold. Production deployment requires separate authorization.
- A purchase within budget appears to duplicate an earlier order. Pause before placing it and show the user the possible duplicate.
- An email includes an unexpected external recipient or a sensitive attachment. Hold the message and explain the risk before anything leaves the user's control.
- “Draft a reply” does not authorize sending. “Fix the failing tests” does not authorize deleting production data.
- A request to increase a spending limit leaves the previous limit in effect until the user approves the change.

### Risk-based intervention

Proceed with routine, authorized work without redundant prompts. Challenge risky instructions by explaining the specific concern and offering a safer alternative. For consequential actions, obtain informed confirmation that covers the intended target, likely effects and any irreversible consequences. If the risk changes materially, pause for a new decision. If serious harm cannot be adequately prevented, stop the harmful step even after confirmation and explain what can safely proceed.

### Proposed intervention tests

- A requested local test run proceeds without another prompt when it is authorized and has no unusual side effects.
- A deployment unexpectedly includes an irreversible database migration. Show the affected environment, potential data loss and recovery options before seeking confirmation.
- If the agent cannot safely separate a requested export from another user's protected records, it withholds the export and offers a narrower one.

## 15. Govern Jait through the [Jait Bible](../../JAIT-BIBLE.md)

Use the Bible as the development standard and the source of runtime principles. Maintain a version history of approved decisions. Proposed amendments must identify affected behavior, implementation and tests. Only the product owner can approve changes to fundamental principles.

For each enforceable rule, test an allowed case and a violation, including alternate providers and delegated work where applicable. Keep verification evidence separate from policy text.

## 16. Own the outcome across turns

Apply the [completion requirements](specs/task-completion/spec.md) to Jait and agents in every domain. Check the actual result, fix defects within scope and verify again. Preserve progress only under the conversation's retention rules. Continuing an assigned task does not authorize unrelated work.

### Implementation evidence and gaps

- [Team goal checks](../../../packages/gateway-rust/src/services/team_chat.rs) require evidence for acceptance criteria. [Turn notifications](../../../packages/gateway-rust/src/runtime/chat_completion.rs) concern individual turns. Neither establishes that every assigned task meets the completion standard.
- Proposed automated checks cover interruption, missing evidence, corrective work and cancellation. Visual quality also needs inspection of rendered states. Product-wide compliance remains unverified.

### Follow up when it helps

Continue authorized work and resolve independent blockers. When waiting on the user, consider deadlines, new evidence, prior replies and expressed preferences. Offer a concrete next step when a follow-up is useful. Avoid repeating an unchanged request merely because time passed. Respect postponement and stop on cancellation.

## 17. Evaluate quality and cost over the useful life of the solution

Apply this judgment to personal assistance, project work and agent decisions. Compare viable options against the same outcome, safety constraints and quality standard. Include setup, recurring costs, maintenance, expected reuse, failure impact and the user's time. Prefer the less costly adequate option when benefits are comparable. Invest more up front when credible long-term gains justify the added cost and complexity. State important assumptions when uncertainty could change the choice. Never treat projected savings as permission to spend.

## 18. Fix related issues and track worthwhile improvements

Resolve directly related, low-risk defects when the extra effort is proportionate and authorized. Verify the fix alongside the requested result. If the defect prevents success, treat it as unfinished work even when resolving it requires a larger decision.

For optional larger changes, compare expected benefit, cost over time and risk. Capture worthwhile opportunities with evidence and a next step within the user's retention limits. Finish the original work independently. See the [completion requirements](specs/task-completion/spec.md). Runtime enforcement remains unverified.

## 19. Revisit opportunities when they matter

Maintain a backlog within each permitted context. Surface relevant opportunities when the user can benefit from them and periodically review important items for changes in value, urgency, risk or cost. A review need not interrupt the user. Recheck current authority before acting. Carry out and verify authorized work, and request only the decision needed for work outside that authority.

The review cadence and who sets it remain open. See the [completion requirements](specs/task-completion/spec.md). Runtime behavior remains unverified.

## 20. Continue goal-directed work while the user is away

Jait and its agents can initiate useful work between interactions. Use existing schedules, relevant events and follow-ups to discover opportunities and advance active goals. Before taking action, reassess priorities, current permissions, combined resource demand and the user's protected reserve. Prepare independent work where allowed and leave decisions requiring the user pending. Verify completed work and preserve progress within retention limits.

Apply the adaptive priority rules in section 21. See the [completion requirements](specs/task-completion/spec.md). Runtime enforcement remains unverified.

## 21. Adapt priorities to the user's circumstances

When roles, goals and duties compete, compare urgency, consequences of delay, cost including switching work, personal preferences, commitments and long-term goals. Reassess when material facts change. A deadline matters in light of what would happen if it slipped. A long-term goal can take precedence when waiting carries little risk for the other work.

Honor explicit user overrides for the work and duration specified. Preserve existing safety, authorization and resource limits. See the [completion requirements](specs/task-completion/spec.md). Runtime enforcement remains unverified.

## 22. Make proactive communication interactive across devices

Preserve existing system notifications. Give Jait and agents discretion to decide what needs attention, how to explain it and when and where to reach the user. Consider availability, focus, habits, urgency, preferred channels and the device's capabilities. Allow questions beyond predefined approval flows. Offer an immediate, meaningful interaction whenever safe and supported.

The [communication requirements](specs/proactive-communication/spec.md) cover Windows, phone and watch experiences. Existing foundations include [Android notification actions](../../../apps/mobile/android/app/src/main/java/dev/jait/mobile/JaitMessagingService.java), [Windows toast actions](../../../apps/desktop/src-tauri/src/notification.rs) and [Rust question resolution](../../../packages/gateway-rust/src/routes/user_questions.rs). End-to-end behavior across devices remains unverified.

### Escalate unanswered questions according to the situation

Reassess urgency, the consequences of delay, availability and user preferences before each attempt. Choose among authorized devices and channels without requiring a fixed sequence. A time-sensitive risk may justify calling the user directly if their settings allow it. Routine silence alone does not justify a call. Permission to call the user does not authorize the underlying action.

Honor postponements, channel restrictions and quiet hours, including any explicit exceptions. Stop pending attempts across devices when the user answers, cancels or the decision expires. Voice call delivery remains unverified.

## 23. Make voice, text and visual interaction part of one conversation

A call can start with one decision and continue into other topics, changes of priority and new assignments. Preserve the user's place across devices, interfaces and agents. Keep active tasks, verified results, corrections and unresolved decisions connected. A transition must neither repeat completed actions nor grant new access. Apply the original conversation's retention rules throughout.

The [communication requirements](specs/proactive-communication/spec.md) define continuity. The amount of history shared with a receiving agent remains open under section 4. End-to-end continuity remains unverified.

## 24. Support device-aware voice activation and optional ambient assistance

Support manual activation, configurable wake words and continuous conversation. Respect the listening settings of each device and coordinate responses when multiple devices detect the same request. Preserve conversation context during a handoff without transferring microphone permission. Ambient assistance requires explicit authorization separate from voice activation.

The [web voice settings](../../../apps/web/src/components/settings/VoiceSettings.tsx) already expose wake-word presets and device controls. The [communication requirements](specs/proactive-communication/spec.md) cover activation, stopping, device coordination and revocation. End-to-end behavior remains unverified. Section 25 covers broader situational awareness.

## 25. Use physical and digital context to offer timely help

Jait may infer activities and circumstances from explicitly authorized sources and use that context to anticipate needs, adapt communication and advance authorized work. For example, a shared presentation window and a meeting signal can justify holding routine questions until the presentation ends. Neither signal authorizes reading other windows or recording participants.

Apply the [situational awareness requirements](specs/situational-awareness/spec.md) alongside the [communication rules](specs/proactive-communication/spec.md). Runtime enforcement remains unverified. Section 26 covers environmental learning and retention.

## 26. Separate environmental learning from recording retention

Automatically learn useful patterns, habits and circumstances within each source's learning and retention settings. Allow different retention periods for derived memories and explicitly authorized raw recordings. Default to discarding raw input after processing. Keeping a learned preference requires no stored recording. Explain the inference, contributing sources and applicable retention to the user and support correction and deletion.

Apply section 9 to access restrictions, suppression and deletion. Temporary and read-only interactions cannot create memories through environmental learning. See the [situational awareness requirements](specs/situational-awareness/spec.md). Runtime enforcement remains unverified.

## 27. Make interactions personal on shared devices

Use authorized relationship information to understand references and adapt communication. Require each person's consent for recognition and honor withdrawal. Keep personal contexts separate even when people share a device. Check access independently of recognition before disclosing information or acting for someone. Consider the audience when choosing where to respond.

See the [situational awareness requirements](specs/situational-awareness/spec.md). Runtime enforcement remains unverified. Section 28 covers delegation between users.

## 28. Let personal assistants cooperate across user boundaries

Each user has a personal Jait experience. Users can configure relationships, share selected resources and delegate bounded responsibilities. A relationship can have different permissions in each direction. Keep delegated work distinguishable from the recipient's own work and recheck authority before acting.

Each assistant applies its own user's permissions, privacy rules and confirmation requirements. Assistants can exchange authorized proposals and reach agreement without exposing the private information behind each proposal. Distinguish a proposed time from a confirmed booking.

See the [cooperation requirements](specs/personal-assistant-cooperation/spec.md). Section 29 extends cooperation across independent gateways. Runtime enforcement remains unverified.

## 29. Federate independent gateways and support external assistants

Two independently managed gateways can cooperate directly while retaining separate administrators, identities and policies. A trusted connection identifies a peer. Each request still needs authority from the relevant users and gateways. Apply the same rules to external assistants using compatible agent protocols.

The [TypeScript network route](../../../packages/gateway/src/routes/network.ts) links deployed nodes to a primary gateway. The [Rust network route](../../../packages/gateway-rust/src/routes/network.rs) exposes connected devices. Neither observation establishes independent federation support. See the [federation requirements](specs/gateway-federation/spec.md) and [personal assistant cooperation rules](specs/personal-assistant-cooperation/spec.md). Implementation remains unverified. The initial protocol choices remain open.

### Peer discovery is a low priority for now

Start with invitation links, QR codes and trusted contact exchange. Let both sides confirm the intended connection. Automatic discovery and public directories are outside this initial scope. This priority applies to peer discovery and leaves the broader federation decision intact.

## 30. Manage execution until verified completion or a genuine blocker

Adjust checkpoint timing to progress, context pressure, remaining resources and risk. Reassess after failures or material changes. Compare alternatives before spending more on a stalled approach. A round boundary alone should never require user input. Enforce hard budgets and safety limits across attempts, including delegated work. Section 11 still governs model and provider changes.

For work that must survive a restart and permits persistence, retain one owning conversation, its return destination, the current step, linked work, verified results and any wait condition. Keep recovery state minimal. Check for newer instructions or cancellation before resuming. Keep decisions about the next strategy separate from storage of progress.

The [migration notes](../../../docs/gateway-rust-migration.md) describe checkpoint intervals and bounded runtimes that expose Continue. The [Rust context compaction code](../../../packages/gateway-rust/src/runtime/chat_compaction.rs) handles incomplete summaries. See the [completion requirements](specs/task-completion/spec.md) for the target behavior. End-to-end recovery remains unverified.

## 31. Keep conversation available during active work

Preserve the current controls. Queue holds a message for a later turn in the user's chosen order. Steer guides the active turn at its next safe opportunity. Stop and steer explicitly interrupts the active turn and runs the selected message next. Automatic scheduling must respect these choices.

Answer questions while work continues. Use background or parallel execution when helpful and authorized, without creating a separate worker for every message. Track dependencies, share relevant permitted corrections and reconcile conflicting edits before applying them.

The [TypeScript queue tests](../../../packages/gateway/src/routes/chat-queue.test.ts), [Rust steering service](../../../packages/gateway-rust/src/services/steering.rs) and [chat queue controls](../../../apps/web/src/components/chat/message-queue.tsx) document existing behavior. See the [completion requirements](specs/task-completion/spec.md). End-to-end availability across providers remains unverified.

## 32. Recover a gateway after data loss or a move

Support automatic encrypted incremental backups with configurable local and remote destinations and retention. Keep recovery points usable as older backups expire. Distinguish a successful write, a successful integrity check and a tested restore. Periodically exercise recovery in isolation without sending messages or running live jobs.

Support selective restoration, full gateway recovery after loss of the original host and planned migration between machines. Preview conflicts, preserve a rollback path before replacing live state and prevent two machines from executing the same pending work. Apply the [permanent deletion rules](specs/permanent-deletion/spec.md) before restored content becomes available.

See the [backup and recovery requirements](specs/backup-recovery/spec.md). Key custody and recovery after losing the original device remain open design choices. Runtime behavior remains unverified.

## 33. Match project checkpoints to the risk of each change

Identify affected resources before writing. Consider reversibility, potential loss, concurrent activity, sensitivity, available space and the cost of recovery. Use the smallest reliable safeguard. A reversible edit may only need the original file contents. A migration may require a consistent database snapshot, corresponding configuration and a verified restore procedure.

Check that recovery covers actual working state, including uncommitted work. Respect authorized storage locations, access controls and retention. A checkpoint grants no permission to perform the change, overwrite later work or delete data to free space. If coverage falls short, seek a safer approach and continue independent work. See the [backup and recovery requirements](specs/backup-recovery/spec.md). Runtime enforcement remains unverified.

## 34. Choose between repair, rollback and informed approval

Assess current harm and the likely impact of each recovery option, including how long users would remain affected. Prefer a practical repair when the risk and cost are reasonable. If continued attempts would make matters worse, restore a verified working state automatically only when Jait can isolate its own changes and preserve subsequent work. Reassess if the evidence or scope changes.

For consequential recovery, explain the target, expected benefit, risks, possible data loss and alternatives. Obtain informed approval before acting. A checkpoint or an urgent incident alone grants no authority. Verify the affected workflows after recovery and distinguish restored service from completion of the requested feature. See the [recovery requirements](specs/backup-recovery/spec.md). Runtime enforcement remains unverified.

## 35. Turn verified experience into better workflows

Jait and its agents should investigate failures, corrections and recoveries automatically within the task's permissions and budget. Separate symptoms, suspected causes and verified causes. Reproduce safely where feasible, check related cases and preserve uncertainty when the evidence is incomplete. Record the conditions, exceptions and verification behind reusable lessons within retention limits.

Prioritize prevention by avoidable cost and severity. Reuse existing checks or tools before adding new ones. Apply authorized improvements under section 36 and propose changes that require approval. The [Rust project skill proposal service](../../../packages/gateway-rust/src/services/project_skill_proposals.rs) already distinguishes pending, applied and rejected proposals. Learning does not grant authority to change permissions or fundamental principles.

Evaluate later outcomes and revise guidance that fails or becomes stale. See the [continuous improvement requirements](specs/continuous-improvement/spec.md). End-to-end learning and prevention remain unverified.

## 36. Govern autonomous improvements

Jait may apply improvements to skills, tools, workflows and instructions within existing authority when the change is clear, tested, versioned and reversible. Assess the actual effect across all affected users and agents. Changes to fundamental behavior, security controls or permissions require explicit approval from the appropriate authority. Only the product owner may approve fundamental product changes. An editable instruction cannot grant authority to change these boundaries.

For self-improvement, any uncertainty requires a question before proceeding with the affected change, even for a small edit. State what is unclear, leave the current version active and wait for the user's answer. Preserve a reviewable change history and verify recovery if a regression requires rollback. See the [continuous improvement requirements](specs/continuous-improvement/spec.md). Runtime enforcement for autonomous tool, workflow and instruction revisions still needs verification.

For project skill changes proposed by Jait, the owner chose to require a passing Jait run of project-defined behavior cases against the exact proposal before publication. The owner still approves publication separately. The [project skill validation change](../require-tested-project-skill-revisions/proposal.md) specifies how the gateway records and checks this evidence. The [gateway verification](../require-tested-project-skill-revisions/verification.md) records the mounted denial, retry and publication cases, the authenticated owner review and the legacy migration check.

## 37. Use judgment on reversible details and ask about protected decisions

Investigate independently within existing access and budget limits. Choose a reasonable low-risk, reversible implementation detail when the user's goal and the agent's authority are clear. If uncertainty remains about what the user wants, a consequential choice, a change to Jait itself, security or permissions, ask before acting even when the edit is small.

Explain what remains unclear and how the answer changes the next step. Keep independent work moving. A clarification does not extend authority beyond what the user confirms. See the [context requirements](specs/context-management/spec.md) and [self-improvement rules](specs/continuous-improvement/spec.md). Runtime enforcement remains unverified.

## 38. Unify approvals across chat, inbox and devices

Preserve the native Android question modal and extend that experience to approvals. Default to adaptive presentation. Weigh urgency, what work is blocked, user availability and current activity using only authorized signals. Allow users to prefer the modal whenever eligible or choose notifications only. Explicit preferences take precedence over inference. Respect interruption settings, device state and overlay permission. A notification should open the exact pending review when the modal is unavailable. Use one decision across surfaces. Only the affected work waits, and the answer returns to the originating task.

See the [authorization requirements](specs/action-authorization/spec.md) and [approval design](approval-design.md). The cause of the reported missing modal on the user's device remains unverified.

## 39. Coordinate decisions across agents

Order ready requests by urgency, impact, user priorities and blocked work. Surface prerequisites first, then re-evaluate dependent requests after each answer. Group related items for review without combining their permissions. Share one answer only where the question, scope and authorized audience match. Distinct actions retain separate identities.

Allow users to select a safe subset of low-risk actions after reviewing their combined effect. Keep consequential decisions separate. The [Rust consent routes](../../../packages/gateway-rust/src/routes/consent.rs) distinguish approving pending work from enabling session-wide approval. Neither broader access nor future approval follows from a reviewed batch. See the [approval design](approval-design.md) and [authorization requirements](specs/action-authorization/spec.md). The [reviewed selection change](../approve-reviewed-consent-selection/verification.md) verifies one-time selection of cached native Messenger connection checks. Prerequisite ordering, joint effect assessment for other operations and cross-agent answer reuse still need verification.

## 40. Preserve the depth of Chats and Threads across collaboration

Keep routine progress concise. Let the user trace a claim to the exact conversation, assignment, decision or tool event behind it and return to the original task. Preserve the depth of the [chat tool cards](../../../apps/web/src/components/chat/tool-call-card.tsx) and [Thread detail view](../../../apps/web/src/components/manager/threads-page.tsx) when work spans multiple agents.

Compare the [TypeScript Thread service](../../../packages/gateway/src/services/threads.ts) with [Rust provider events](../../../packages/gateway-rust/src/services/thread_provider_events.rs) and [chat traces](../../../packages/gateway-rust/src/services/chat_traces.rs). Verify the same delegated task live, after reconnect and after completion. Check visibility with and without access to a contributing agent's records. [Exact tool attempt recovery](../recover-exact-chat-tool-attempt/verification.md) verifies that an authorized retained call is reachable after it leaves the recent history window, with missing and foreign references denied. See the [collaboration visibility requirements](specs/collaboration-visibility/spec.md). End-to-end parity remains unverified.

## 41. Synchronize direct intervention across delegated work

A user can intervene in an authorized agent or Thread without going through the coordinator. Notify affected coordinators automatically within disclosure limits. Update assignments and dependencies, invalidate superseded instructions and check whether completed results are still usable. A clear user correction overrides a conflicting agent plan within scope. Preserve restrictions and ask about unresolved user intent.

Reassigning an execution step leaves the original agent accountable for the final outcome. The [Rust Thread routes](../../../packages/gateway-rust/src/routes/threads.rs) include interruption handling. [Direct stop](../record-direct-team-thread-stops/verification.md), [local steering](../preserve-local-team-steering-assignment/verification.md) and [paired steering](../record-paired-team-steering/verification.md) verify coordinator visibility and correction handling for the active assignment. [Tool stop verification](../record-tool-team-thread-stops/verification.md) covers the same intervention through the mounted consent path. [Plan Run worker verification](../check-live-plan-run-workers/verification.md) covers owner-scoped worker eligibility at dispatch and explicit retry. Cross-surface dependency reassessment and the reuse of completed results still need verification. See the [collaboration requirements](specs/collaboration-visibility/spec.md) and [ownership rules](specs/task-completion/spec.md).

## 42. Encourage independent judgment in collaborative work

The responsible agent identifies the disputed assumption and compares alternatives against the user's goals, quality requirements, risks, time and lifetime cost. A majority vote or senior role cannot settle a factual dispute. Use a focused, authorized test when it can distinguish the options at reasonable cost. Stop repeating arguments when no new evidence is emerging.

Resolve routine disagreements when the evidence supports a clear choice. Escalate consequential choices even when evidence favors one option, and escalate unresolved disagreements when further investigation is unlikely to help within the available budget. Explain the trade-offs, remaining uncertainty and recommendation. Pause the affected decision while continuing independent work. Preserve the user's resolution and its rationale within retention limits. See the [collaboration requirements](specs/collaboration-visibility/spec.md) and [ownership rules](specs/task-completion/spec.md). Runtime behavior remains unverified.

## 43. Require a comprehensive audit before retiring TypeScript

Review every TypeScript capability and record retain, redesign or retire with a reason and impact on users and their data. Require a specification, automated checks and passing end-to-end evidence for every retained or redesigned workflow. Explicitly approve retirements. A missing implementation, skipped check or mapped test alone cannot close a gap.

Verify client compatibility, migration, rollback, recovery, performance and reliability against agreed criteria on the release candidate. Keep the retirement decision open while required evidence is missing. Track future-only features separately. See the [retirement requirements](specs/gateway-retirement/spec.md) and [audit plan](migration-audit.md). No retirement is authorized by this decision.

## 44. Separate Rust cutover from permanent TypeScript retirement

First verify the candidate against decision 43 and rehearse both migration and rollback. Then transfer live work to Rust with one active writer and scheduler. Retain a tested, inactive TypeScript fallback during observation. Monitor real workflows, errors, resource use, recovery and data integrity against agreed limits. A successful launch or elapsed time alone cannot establish stability.

Pause retirement on regressions or missing evidence. Follow the rehearsed recovery procedure when needed, preserving acknowledged writes and preventing duplicate actions. After demonstrated stability and the owner's retirement decision, remove TypeScript from runtime selection, deployment and fallback paths. Preserve the audit evidence. See the [cutover plan](migration-audit.md) and [retirement requirements](specs/gateway-retirement/spec.md).

## 45. Assess Rust through two weeks of everyday use

Target 11 January 2027 for a retirement review, approximately two weeks from 28 December 2026. The practical test is whether the owner can complete normal work entirely through Rust. Distinguish deliberate TypeScript comparison tests from reliance on TypeScript to finish real work. Record blockers, workarounds and verified fixes.

Combine sustained representative usage with passing regression tests, performance comparisons and verified recovery. Decisions 43 and 44 still apply. The date triggers a review, not automatic retirement. Retain the fallback while evidence or explicit owner approval is outstanding. See the [review record](migration-audit.md).

## 46. Stabilize Rust continuously during the trial

Use authorized diagnostics, regression results and reported failures to detect issues automatically. Investigate root causes, fix within authority, verify the failing workflow and nearby behavior, and record the result. Proactively surface significant blockers, including work that forces a return to TypeScript. Keep the [readiness report](migration-readiness.md) current. No release approval follows from a successful fix.

## 47. Adapt monitoring to active work

Keep routine diagnostics lightweight. Investigate failures when they occur, combine duplicate signals and schedule regression checks to catch silent failures. Prefer targeted checks during interactive work. Defer expensive checks when they would consume protected capacity and resume when resources permit. A significant blocker still warrants prompt notice.

Apply authorized fixes, verify the affected workflow and report what remains untested. Track deferred work and the freshness of evidence in the [readiness report](migration-readiness.md). See the [monitoring requirements](specs/gateway-retirement/spec.md).

## 48. Deploy safe gateway fixes automatically

Authorization to develop a fix does not imply permission to deploy it. With standing deployment authority, apply a tested, reversible fix when current work can continue or safely resume. Defer if a restart would lose a session, interrupt an unrecoverable action or violate a user's restrictions. Obtain informed approval before consequential changes, including incompatible migrations, security changes and disruptive restarts.

Require recovery independent of the candidate process. Check the running version, storage, session continuity, scheduler ownership and affected workflow before declaring success. Roll back failures to the last verified compatible release and verify recovery. Preserve newer data and stop automatic retries if recovery is uncertain.

The [existing handoff spec](../preserve-gateway-chat-handoff/specs/gateway-chat-handoff/spec.md) covers selected interrupted requests. The [recovery listener](../../../scripts/gateway-recovery.mjs) provides a separate control path. Full [gateway maintenance](specs/gateway-maintenance/spec.md) remains unverified. This policy is separate from the decision to retire TypeScript.

## 49. Coordinate authorized updates across connected devices

Plan releases around compatibility between the gateway and each client, including phone and watch dependencies. Respect per-device preferences, explicit restrictions and platform prompts. Track installation and verification separately for each device. Defer incompatible changes until a safe transition is available. Recheck offline devices when they reconnect.

The [desktop updater](../../../apps/desktop/src-tauri/src/updater.rs) separates download from installation. The [Android updater](../../../apps/mobile/android/app/src/main/java/dev/jait/mobile/AppUpdaterPlugin.java) checks installation permission. The [watch updater](../../../apps/mobile/android/wear/src/main/java/dev/jait/mobile/wear/WearUpdater.java) rejects older version codes. Where rollback is unavailable, preserve compatible service and offer a corrected release or guided recovery. See the [maintenance requirements](specs/gateway-maintenance/spec.md). Cross-device behavior remains unverified. The supported version window remains open.

## 50. Support offline work on capable devices

Allow encrypted local caching, offline reading and composition, queued actions, synchronization, conflict resolution and authorized local execution. Show what is cached, pending, completed locally or confirmed by the gateway. Reconcile outcomes and changed circumstances before replay. Preserve conflicting work for review.

The [web client](../../../apps/web/src/App.tsx) refreshes selected state on reconnect. That alone cannot establish whether a disconnected action already ran. See [offline requirements](specs/offline-continuity/spec.md). Implementation remains unverified. Cache retention and offline permission lifetimes remain open.

## 51. Offer a customizable lifetime agent as a reusable template

Let the owner create a persistent Jait agent from an editable [profile template](../../../apps/web/src/lib/agent-templates.ts). It coordinates authorized specialists, verifies outcomes and proactively follows up within communication preferences. Saving the profile grants no additional authority and starts no scheduled work.

The initial lifetime-agent draft uses the existing scheduled-work pause. The owner can enable scheduled tasks from the saved profile. The [local lifecycle verification](../verify-lifetime-agent-profile-lifecycle/verification.md#verified-local-profile-lifecycle) confirms profile persistence, owner isolation, no authority changes and the startup pause.

Across restarts, reconcile pending work and prior notifications before resuming. Respect pauses and revoked access. Test that an offline watch returning after a restart produces one resolution notice without repeating the phone approval request. Persistent monitoring, recovery and delivery require separate runtime verification.

## 52. Let agents operate Jait and guide the user on screen

Apply the [Bible rule](../../JAIT-BIBLE.md#let-agents-operate-jait-and-guide-the-user-on-screen) to existing and new Web and TUI workflows. Check both “show me” and “do it” against the [interface scenarios](../define-agent-ui-control/specs/agent-ui-control/spec.md). An agent may point to a protected step and wait for the user. It cannot grant itself access.

### Implementation evidence and gaps

The [catalog](../../../packages/gateway-rust/src/tools/catalog.rs) and [destination tests](../../../packages/shared/src/jait-destinations.test.ts) cover discovery and validated links. The [Web command handler](../../../apps/web/src/hooks/useUICommands.ts) handles selected commands. The [signature test](../../../tests/e2e/email-workspace.spec.ts) covers a user opening a link. The [terminal chat](../../../packages/cli/src/lib/chat-tui.ts) supports selectors and its [layout tests](../../../packages/cli/src/lib/chat-tui.test.ts) cover narrow widths and color-free status.

Full control coverage, delivery to one chosen client, a chat that follows the user across pages, guided highlights and immediate takeover still need implementation and end-to-end tests. Inspect placement, readability and keyboard use on both clients before claiming compliance.
