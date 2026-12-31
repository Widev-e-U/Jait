# Product requirement evidence

The [Jait Bible](../../JAIT-BIBLE.md), [product decisions](decisions.md) and [runtime compliance map](runtime-compliance.md) define the scope of this record. Each row links to the product scenarios. The verification records describe the allowed and denied behavior exercised in the Rust gateway and preserve the limits of each result. A pending scenario still needs implementation, verification or the linked product decision.

## Action authorization

| Requirement | Rust evidence and remaining work |
| --- | --- |
| [Honor clear instructions within authority](specs/action-authorization/spec.md#requirement-honor-clear-instructions-within-authority) | The [consent executor][consent] checks live tool authority. [Session consent verification][session-consent] covers denied calls when permission persistence fails. A transaction-wide financial commitment check and confirmation when an audience changes across channels remain open under [Decision 14][d14]. |
| [Review email by default](specs/action-authorization/spec.md#requirement-review-email-by-default) | The [mail reviewer][mail] resolves the sending account and final message. [IMAP reply verification][imap] compares the reviewed message with the SMTP message. [Outlook draft verification][outlook] covers stale draft state and changed authority. Editable review of all send paths, including sensitive attachments, remains open under [Decision 14][d14]. |
| [Review outgoing communication across channels](specs/action-authorization/spec.md#requirement-review-outgoing-communication-across-channels) | The [mail reviewer][mail] provides sender and final body review for email. Public issue comments and direct-to-group audience changes still need review and dispatch evidence under [Decision 14][d14]. |
| [Enforce explicit draft exceptions at dispatch](specs/action-authorization/spec.md#requirement-enforce-explicit-draft-exceptions-at-dispatch) | The [SMTP authority cases][smtp] exercise a grant revoked while dispatch is in progress. A reusable explicit exception scoped by sender, recipient, workflow, audience and risk still needs implementation and retry coverage under [Decision 14][d14]. |
| [Synchronize interactive approvals across devices](specs/action-authorization/spec.md#requirement-synchronize-interactive-approvals-across-devices) | The [consent routes][consent-routes] accept an owner decision. [Socket verification][consent-socket] covers binding a pending snapshot to its owner socket. The same editable draft and its current review state from the inbox, chat and notification still need a cross-device check under [Decision 38][d38]. |
| [Choose Android presentation according to context](specs/action-authorization/spec.md#requirement-choose-android-presentation-according-to-context) | [Mobile consent tests][mobile-consent] cover account ownership at resolution. App activity, presentation preferences and fallback to notification require Android client scenarios under [Decision 38][d38]. |
| [Preserve decisions across surfaces](specs/action-authorization/spec.md#requirement-preserve-decisions-across-surfaces) | The [consent routes][consent-routes] and [saved approval verification][session-consent] cover owner and persistence gates. A changed draft on a returning offline device and synchronization of distinct agent approvals remain under [Decisions 38 and 39][d38]. |
| [Coordinate pending decisions across agents](specs/action-authorization/spec.md#requirement-coordinate-pending-decisions-across-agents) | [Question settlement][questions] binds an answer to a saved question. Prioritization, identifying equivalent questions across separately scoped agents and confirming dependencies between approvals remain under [Decision 39][d39]. |
| [Limit batch approval to reviewed safe actions](specs/action-authorization/spec.md#requirement-limit-batch-approval-to-reviewed-safe-actions) | [Reviewed selection verification][selection] covers an explicit, one-time batch of eligible Messenger connection checks and rejects mixed, changed or foreign selections. Eligibility for other effects and their combined risk remains under [Decision 39][d39]. |
| [Control autonomy within authorized boundaries](specs/action-authorization/spec.md#requirement-control-autonomy-within-authorized-boundaries) | The [consent executor][consent] resolves authority for Chat and scheduled work. [Shared settings verification][settings] covers disabled tools, Plan Run tool bounds and supervised ACP. [Browser-profile review](../require-individual-browser-profile-review/verification.md#mounted-and-authenticated-results) covers individual approval even in Full Access. Expiry and revocation of a general purpose-bound elevation still need cross-route evidence under [Decision 6][d6]. |
| [Respect chat mode for external requests](specs/action-authorization/spec.md#requirement-respect-chat-mode-for-external-requests) | [Runtime instructions][chat-instructions] steer assessment before external calls. [External request verification][external-requests] records the passing Full Access, Supervised and provider-switch cases. Whether a particular proposed disclosure needs a chat question remains a model judgment governed by those instructions. |
| [Preserve agent autonomy during delegation](specs/action-authorization/spec.md#requirement-preserve-agent-autonomy-during-delegation) | [Thread handoff authority][handoff-authority] derives restrictions from the receiving profile and recorded grants. [Team and scheduled verification][settings] covers bounded authority and [creator binding][creator-binding] covers project scope. End-to-end sharing of a single-use grant and exact-directory movement remain open under [Decision 6][d6] and the [creator binding choice][creator-choice]. |

## Context management

| Requirement | Rust evidence and remaining work |
| --- | --- |
| [Preserve source history during structured compaction](specs/context-management/spec.md#requirement-preserve-source-history-during-structured-compaction) | The [history checkpoint][compaction] preserves underlying messages. [Compaction verification][recent-instructions] covers retained instructions. [Request review authority verification][request-source] rechecks linked sources. Access changes across all providers remain under [Decision 12][d12]. |
| [Select relevant evidence dynamically](specs/context-management/spec.md#requirement-select-relevant-evidence-dynamically) | [Request fitting][request-fit] selects a bounded native request. [Projection verification][recent-projection] covers retaining active instructions and [chat edit verification][chat-edit] covers superseded turns. Semantic relevance across all allowed history and memory sources remains under [Decision 12][d12]. |
| [Budget context for the active model and task](specs/context-management/spec.md#requirement-budget-context-for-the-active-model-and-task) | [Context budgets][context-budget] estimate usage and prune tool context. [Checkpoint boundary verification][checkpoint-review] covers a native request resized for the model. Provider-specific parity under changed capacity remains under [Decision 12][d12]. |
| [Explain request context and its cost](specs/context-management/spec.md#requirement-explain-request-context-and-its-cost) | [Chat request review][chat-settings] exposes native request inputs. [Tool source verification][tool-review] and [usage basis verification][usage-review] cover source pointers and aggregate usage labels. Equivalent traces for provider-owned context remain under [Decision 12][d12]. |
| [Apply user controls when assembling context](specs/context-management/spec.md#requirement-apply-user-controls-when-assembling-context) | [Chat memory binding][chat-memory] and [source recheck verification][request-source] check current scope. [Fresh Chat][fresh], [isolated Chat][isolated] and [temporary Chat][temporary] verify the existing modes and denied sources. Persistent source exclusions and what to do when a request implies broader context remain under [Decisions 8 and 12][d8]. |
| [Reconcile evidence with the user's intent](specs/context-management/spec.md#requirement-reconcile-evidence-with-the-users-intent) | [Superseded turn verification][chat-edit] checks changed stored Chat content. Reconciling differently scoped sources and asking when two targets remain plausible are model judgments under [Decision 37][d37]. |
| [Maintain accurate knowledge over time](specs/context-management/spec.md#requirement-maintain-accurate-knowledge-over-time) | [Memory source verification][memory-sources] checks retained provenance. [Chat memory scope verification][memory-scope] covers account and project limits. Automatic capture defaults, permission-aware deduplication and suppression in derived history remain under [Decisions 4 and 9][d4]. |
| [Decide when to ask the user](specs/context-management/spec.md#requirement-decide-when-to-ask-the-user) | The [questions route][question-route] enforces who can answer, and [external request guidance][chat-instructions] specifies when to ask. Whether an interpretation is sufficiently clear or consequential is a model judgment under [Decision 37][d37]. |

## Proactive communication

| Requirement | Rust evidence and remaining work |
| --- | --- |
| [Choose when and where to communicate](specs/proactive-communication/spec.md#requirement-choose-when-and-where-to-communicate) | [Notification delivery][notification] maintains owner visibility. [Queued push verification][queued-attention] checks that mobile attention is still pending. Presence, focus and time-sensitive channel choice still need device evidence under [Decision 22][d22]. |
| [Let the user resolve a question from the notification](specs/proactive-communication/spec.md#requirement-let-the-user-resolve-a-question-from-the-notification) | [Owner question HTTP verification][questions] and [mobile consent tests][mobile-consent] verify authenticated resolution and denial. A watch quick choice, free-form reply and limited sensitive display need client scenarios under [Decision 22][d22]. |
| [Resolve each question once across devices](specs/proactive-communication/spec.md#requirement-resolve-each-question-once-across-devices) | [Question ownership tests][question-tests] exercise owner answer and cancellation. [Reconnect verification][question-reconnect] checks settlement ordering. [Queued push verification][queued-attention] covers resolved, dismissed and expired work. |
| [Escalate unanswered questions proportionately](specs/proactive-communication/spec.md#requirement-escalate-unanswered-questions-proportionately) | [Queued push verification][queued-attention] shows that settling a request suppresses obsolete mobile delivery. A voice-call channel, quiet-hours escalation and cancellation of a queued call require evidence under [Decision 22][d22]. |
| [Continue conversations across modes, devices and agents](specs/proactive-communication/spec.md#requirement-continue-conversations-across-modes-devices-and-agents) | [Temporary Chat verification][temporary] checks the owner reconnect and provider change for one live session. The [voice gateway tests][voice-tests] exercise the voice session. Transfer of a private voice conversation across devices and specialists remains under [Decision 23][d23]. |
| [Control voice activation across devices](specs/proactive-communication/spec.md#requirement-control-voice-activation-across-devices) | The [wake reviewer][wake] checks candidate activation. [Mounted wake tests][wake-tests] cover missing authorization and missing reviewer. Manual activation and duplicate wake reconciliation across devices remain under [Decision 24][d24]. |
| [Authorize ambient assistance separately](specs/proactive-communication/spec.md#requirement-authorize-ambient-assistance-separately) | [Wake review][wake] concerns activation. Purpose-specific ambient access and stopping capture on revocation still need their own gateway and device scenarios under [Decision 24][d24]. |

## Task completion

| Requirement | Rust evidence and remaining work |
| --- | --- |
| [Verify the user outcome](specs/task-completion/spec.md#requirement-verify-the-user-outcome) | [Completion retry verification][completion] covers evidence review, low-confidence results and repeated unsuccessful attempts. Direct interaction and checking a nontechnical deliverable remain agent verification duties under [Decision 16][d16]. |
| [Continue accepted work across turns](specs/task-completion/spec.md#requirement-continue-accepted-work-across-turns) | [Loop dispatch][loop-dispatch] handles a saved goal across turns. [Saved wait verification][waits] checks tracked terminal evidence, and [stop recovery verification][stop] checks a newer owner stop. Follow-up timing after the user postpones a decision still needs evidence under [Decision 16][d16]. |
| [Compare costs over the expected lifetime](specs/task-completion/spec.md#requirement-compare-costs-over-the-expected-lifetime) | [Model review budget verification][plan-budget] covers bounded model use in Plan Runs. A total-cost comparison for recurring and one-time work remains an agent decision under [Decision 17][d17]. |
| [Exercise judgment on related improvements](specs/task-completion/spec.md#requirement-exercise-judgment-on-related-improvements) | [Plan Run dependency checks][plan-claims] bound admitted execution. Fixing, tracking or asking about a related issue depends on the task and original authorization under [Decision 18][d18]. |
| [Revisit and act on worthwhile opportunities](specs/task-completion/spec.md#requirement-revisit-and-act-on-worthwhile-opportunities) | [Scheduled responsibility verification][recurring] checks changed authority before dispatch. Proactive review of saved opportunities needs a cadence and an owner for changes under [Decision 19][d19]. |
| [Advance active goals between interactions](specs/task-completion/spec.md#requirement-advance-active-goals-between-interactions) | [Loop dispatch][loop-dispatch] and [scheduled responsibility verification][recurring] provide bounded continuation. The behavior of personal reserves and stale quota data needs the choices in [Decision 7][d7]. |
| [Adapt priorities and honor explicit overrides](specs/task-completion/spec.md#requirement-adapt-priorities-and-honor-explicit-overrides) | [Queue authority verification][chat-queue] checks admitted queue changes. Priority across unrelated work, deadlines and timed overrides remains under [Decision 21][d21]. |
| [Reassess execution and adapt the approach](specs/task-completion/spec.md#requirement-reassess-execution-and-adapt-the-approach) | The [loop guard][loop-guard] rechecks completion. [Completion retry verification][completion] and [continuous call allowance verification][continuous] cover repeated attempts and bounded rounds. Shared budget exhaustion is a separate scenario under [Decision 30][d30]. |
| [Recover ongoing work without duplicating effects](specs/task-completion/spec.md#requirement-recover-ongoing-work-without-duplicating-effects) | [Restart recovery][chat-recovery] checks reconciliation of tracked execution. [Terminal settlement verification][terminal-recovery] covers missing, expired and foreign receipts. [Stop recovery verification][stop] covers a newer cancellation. Coverage of arbitrary external effects depends on their receipts and idempotency under [Decision 30][d30]. |
| [Preserve interactive control during concurrent work](specs/task-completion/spec.md#requirement-preserve-interactive-control-during-concurrent-work) | The [steering service][steering] manages owned steering. [Queue verification][chat-queue], [undelivered steering checklist][undelivered] and [independent Plan Run verification][plan-independent] exercise allowed and denied queue, steering and dependency paths. Client display of definitively undelivered guidance is still open under [Decision 31][d31]. |
| [Choose when to work independently, delegate or collaborate](specs/task-completion/spec.md#requirement-choose-when-to-work-independently-delegate-or-collaborate) | [Plan Run dispatch verification][plan-independent] checks prerequisites and independent work. Choosing who contributes and whether the coordination cost is justified remains an agent judgment under [Decisions 5 and 7][d7]. |
| [Retain accountability for delegated outcomes](specs/task-completion/spec.md#requirement-retain-accountability-for-delegated-outcomes) | [Team goal verification][team-goal] checks owner-approved outcomes and refusal on stale or failed readback. The coordinating agent still needs to check combined contributions and unresolved scope under [Decisions 16 and 42][d42]. |

## Collaboration visibility

| Requirement | Rust evidence and remaining work |
| --- | --- |
| [Trace concise progress to live work](specs/collaboration-visibility/spec.md#requirement-trace-concise-progress-to-live-work) | [Loop progress][loop-progress] persists checkpoints. [Exact tool attempt verification][exact-tool] covers older retained attempts, retries and denied lookups. Linking every product-facing update to authorized task detail remains under [Decision 40][d40]. |
| [Preserve accurate history and cost visibility](specs/collaboration-visibility/spec.md#requirement-preserve-accurate-history-and-cost-visibility) | [History and usage review][usage-review] covers native usage basis and [notification reconnect verification][notification-reconnect] covers owner cursor ordering. Cost aggregation across private and shared Threads remains under [Decision 40][d40]. |
| [Synchronize direct intervention at every authorized level](specs/collaboration-visibility/spec.md#requirement-synchronize-direct-intervention-at-every-authorized-level) | [Team steering verification][team-steer] and [team stop verification][team-stop] check authorized intervention, denials and late settlement. [Plan dependency verification][plan-depend] covers changed prerequisites. The [authenticated retry and restart cases][plan-retry-binary] cover denied callers, rollback on conflict and renewed eligibility. Team assignment-to-milestone identity and cross-surface reassignment remain under [Decision 41][d41]. |
| [Resolve disagreements through independent assessment and evidence](specs/collaboration-visibility/spec.md#requirement-resolve-disagreements-through-independent-assessment-and-evidence) | [Completion review verification][completion] exercises evidence review for a Chat goal. Comparing competing assessments and resolving or escalating consequential disagreements remain agent duties under [Decision 42][d42]. |

## Backup and recovery

| Requirement | Rust evidence and remaining work |
| --- | --- |
| [Maintain encrypted, recoverable backup history](specs/backup-recovery/spec.md#requirement-maintain-encrypted-recoverable-backup-history) | The [deployment handoff][deployment-handoff] makes a temporary local SQLite copy. Encrypted increments, retention and destination retries need a backup service. Key custody and recovery after loss of the original host need [Decision 32][d32]. |
| [Verify integrity and actual recoverability](specs/backup-recovery/spec.md#requirement-verify-integrity-and-actual-recoverability) | The [deployment handoff][deployment-handoff] checks the temporary checkpoint's SQLite integrity. A backup chain and isolated restore including scheduled work need the backup format and recovery authority in [Decision 32][d32]. |
| [Restore selected data or migrate the whole gateway](specs/backup-recovery/spec.md#requirement-restore-selected-data-or-migrate-the-whole-gateway) | [Chat handoff scenarios][chat-handoff] exercise selected interrupted requests. Selective restore, suppression of deleted data and handling two live hosts require separate restore scenarios under [Decision 32][d32]. |
| [Protect affected project resources before changes](specs/backup-recovery/spec.md#requirement-protect-affected-project-resources-before-changes) | [Local file recovery verification][file-recovery] checks that undo preserves newer user edits. Recovery points for non-versioned resources, coordinated database changes and storage-budget enforcement remain under [Decision 33][d33]. |
| [Choose and verify a proportionate recovery](specs/backup-recovery/spec.md#requirement-choose-and-verify-a-proportionate-recovery) | [Local file recovery verification][file-recovery] covers denial for changed files and partial recovery. A safe rollback of wider data writes requires recovery authority, current data checks and an affected-workflow check under [Decision 34][d34]. |

## Continuous improvement

| Requirement | Rust evidence and remaining work |
| --- | --- |
| [Validate the cause before generalizing](specs/continuous-improvement/spec.md#requirement-validate-the-cause-before-generalizing) | [Scheduled skill review verification][skill-review] checks that the completed source Thread and excerpt are still current. Establishing causation or distinguishing a changed user instruction from failure remains a reviewer duty under [Decision 35][d35]. |
| [Reuse lessons within authorized contexts](specs/continuous-improvement/spec.md#requirement-reuse-lessons-within-authorized-contexts) | [Chat memory scope verification][memory-scope] and [skill review verification][skill-review] cover current project and source authority. Reuse across agents still depends on explicit audience and sharing rules in [Decision 4][d4]. |
| [Prevent recurrence and evaluate improvements](specs/continuous-improvement/spec.md#requirement-prevent-recurrence-and-evaluate-improvements) | [Project skill test verification][skill-test] checks whether an exact proposed skill passes its project cases. Comparing upkeep and measuring effects after activation remain under [Decision 35][d35]. |
| [Govern autonomous changes to Jait](specs/continuous-improvement/spec.md#requirement-govern-autonomous-changes-to-jait) | The [owner test route][skill-test-route] records evidence and the [apply path][skill-apply] rechecks it. [Skill test verification][skill-test] covers stale, failed and foreign cases. [Reviewed reversal verification][skill-revert] covers authorized restoration. Other kinds of self-change require their own tests and authority checks under [Decision 36][d36]. |

## Gateway federation

| Requirement | Rust evidence and remaining work |
| --- | --- |
| [Establish decentralized trust between independent gateways](specs/gateway-federation/spec.md#requirement-establish-decentralized-trust-between-independent-gateways) | [Node pairing][nodes] covers connections to devices. Trust and revocation between independent gateways need the peer topology and protocol chosen in [Decision 29][d29]. |
| [Preserve authorization across agent protocols](specs/gateway-federation/spec.md#requirement-preserve-authorization-across-agent-protocols) | The [consent executor][consent] checks local authority. An external assistant's claims of approval and protocols that cannot carry required restrictions need an interoperable definition and tests under [Decision 29][d29]. |
| [Connect by invitation or trusted contact exchange](specs/gateway-federation/spec.md#requirement-connect-by-invitation-or-trusted-contact-exchange) | [Network routes][network] handle local network settings. Peer invitation identity, introduction and revocation need the trust setup in [Decision 29][d29]. |

## Gateway maintenance

| Requirement | Rust evidence and remaining work |
| --- | --- |
| [Deploy only authorized and reversible gateway fixes](specs/gateway-maintenance/spec.md#requirement-deploy-only-authorized-and-reversible-gateway-fixes) | The [maintenance service][maintenance] records maintenance checks. Installing an exact verified candidate under standing deployment authority, admission when current work can safely resume and approval for a consequential migration remain under [Decision 48][d48]. |
| [Preserve work across restart](specs/gateway-maintenance/spec.md#requirement-preserve-work-across-restart) | [Chat restart verification][restart] checks graceful redeploy and an excluded stopped Chat. [Chat handoff scenarios][chat-handoff] cover the imported owner request. A release must verify its unrecoverable action admission and scheduler ownership under [Decision 48][d48]. |
| [Verify the running release and recover from failure](specs/gateway-maintenance/spec.md#requirement-verify-the-running-release-and-recover-from-failure) | The [recovery listener][recovery-listener] provides a separate control path. Post-start workflow probes and safe rollback verification for a particular candidate need the [release readiness evidence][readiness] and installation authority in [Decision 48][d48]. |
| [Coordinate compatible updates across devices](specs/gateway-maintenance/spec.md#requirement-coordinate-compatible-updates-across-devices) | The [desktop updater][desktop-update] separates download from installation. Cross-device compatibility needs the version window, preferences and rollout rules in [Decision 49][d49]. |
| [Verify and recover each client update](specs/gateway-maintenance/spec.md#requirement-verify-and-recover-each-client-update) | The [watch updater][watch-update] rejects older version codes. Running-version and real interaction checks, including compatible recovery when the platform bars rollback, remain under [Decision 49][d49]. |

## Gateway retirement

| Requirement | Rust evidence and remaining work |
| --- | --- |
| [Account for the entire reference gateway](specs/gateway-retirement/spec.md#requirement-account-for-the-entire-reference-gateway) | The [native inventory preflight][native-preflight] and [readiness results][readiness] account for discovered interfaces. Retirement of an interface or its saved data still needs the individual product decisions and candidate scope in [Decision 43][d43]. |
| [Prove each retained or redesigned workflow](specs/gateway-retirement/spec.md#requirement-prove-each-retained-or-redesigned-workflow) | The [migration suite][migration-suite] supports comparable workflow runs. The [migration audit][migration-audit] records the candidate-specific workflow, compatibility and source requirements still due under [Decision 43][d43]. |
| [Demonstrate operational readiness](specs/gateway-retirement/spec.md#requirement-demonstrate-operational-readiness) | The [readiness record][readiness] links the working-tree checks. It requires a pinned candidate, comparative performance, a recovery rehearsal and representative migration and rollback runs under [Decisions 43 and 44][d44]. |
| [Control the transition to Rust and retire the fallback](specs/gateway-retirement/spec.md#requirement-control-the-transition-to-rust-and-retire-the-fallback) | [Deployment handoff source][deployment-handoff] and [restart verification][restart] cover bounded restart behavior. Candidate cutover, rollback after new writes, observation and permanent fallback retirement require [Decision 44][d44] sign-off. |
| [Demonstrate stability through real work](specs/gateway-retirement/spec.md#requirement-demonstrate-stability-through-real-work) | The [migration audit][migration-audit] records the live trial requirement. Local fixtures cannot replace the representative two-week trial or sign-off from [Decision 45][d45]. |
| [Maintain readiness during the Rust trial](specs/gateway-retirement/spec.md#requirement-maintain-readiness-during-the-rust-trial) | The [readiness record][readiness] lists incident and evidence freshness criteria. Fallback incidents, owner-approved changes and current release evidence are evaluated during the trial under [Decision 46][d46]. |
| [Adapt stabilization to workload and evidence](specs/gateway-retirement/spec.md#requirement-adapt-stabilization-to-workload-and-evidence) | [Ordinary Chat failure verification][ordinary-failure] checks the native failure notice. Scheduled diagnostics under workload pressure and absent monitoring signals still need trial evidence under [Decision 47][d47]. |

## Offline continuity

| Requirement | Rust evidence and remaining work |
| --- | --- |
| [Read and compose privately while disconnected](specs/offline-continuity/spec.md#requirement-read-and-compose-privately-while-disconnected) | The [web reconnect path][web-reconnect] refreshes selected state. Protected offline cache and drafts require device storage behavior and the retention limit in [Decision 50][d50]. |
| [Reconcile queued work before execution](specs/offline-continuity/spec.md#requirement-reconcile-queued-work-before-execution) | [Chat recovery verification][terminal-recovery] checks owner-scoped terminal settlements. Offline device actions require durable identities, fresh authority and a conflict protocol under [Decision 50][d50]. |
| [Bound offline execution to device authority](specs/offline-continuity/spec.md#requirement-bound-offline-execution-to-device-authority) | [Node permissions][node-permissions] are a gateway check on connected devices. Local execution while disconnected and expiry and revocation rules need the permission lifetime in [Decision 50][d50]. |

## Permanent deletion

| Requirement | Rust evidence and remaining work |
| --- | --- |
| [Review the impact before permanent deletion](specs/permanent-deletion/spec.md#requirement-review-the-impact-before-permanent-deletion) | [Memory tools][memory-tools] accept a selected entry ID for ordinary removal. The broader permanent-deletion request still needs an owner-scoped inventory, explicit confirmation bound to reviewed copies, and separate approval for wider loss under [Decision 9][d9]. |
| [Erase confirmed information and prevent restoration](specs/permanent-deletion/spec.md#requirement-erase-confirmed-information-and-prevent-restoration) | [Single-entry verification][entry-removal] shows rollback if the selected ID reappears. Selective erasure of original and derived records and suppression during reconnect and restore still need implementation under [Decisions 9 and 32][d9]. |
| [Verify and report deletion without retaining the deleted content](specs/permanent-deletion/spec.md#requirement-verify-and-report-deletion-without-retaining-the-deleted-content) | [Single-entry verification][entry-removal] confirms absence by independent reads and keeps raw storage errors private. A report spanning storage, summaries, indexes, backups and external providers still needs a defined copy inventory and verification path under [Decision 9][d9]. |

## Personal assistant cooperation

| Requirement | Rust evidence and remaining work |
| --- | --- |
| [Give each user independent control over sharing](specs/personal-assistant-cooperation/spec.md#requirement-give-each-user-independent-control-over-sharing) | [Project membership tests][membership] cover resource-level user access. Shared personal resources and per-assistant sharing grants need a cooperation protocol under [Decision 28][d28]. |
| [Delegate bounded responsibilities](specs/personal-assistant-cooperation/spec.md#requirement-delegate-bounded-responsibilities) | [Thread handoff authority][handoff-authority] derives local grants. An independently controlled assistant’s expiring assignment and queued revocation still need their own authority and lifecycle under [Decision 28][d28]. |
| [Coordinate without disclosing private context](specs/personal-assistant-cooperation/spec.md#requirement-coordinate-without-disclosing-private-context) | [Chat memory binding][chat-memory] checks local account and project scope. A proposal exchange between assistants that reveals only authorized availability requires a separate protocol and tests under [Decision 28][d28]. |

## Situational awareness

| Requirement | Rust evidence and remaining work |
| --- | --- |
| [Respect the scope of each observation](specs/situational-awareness/spec.md#requirement-respect-the-scope-of-each-observation) | [Meeting recording routes][meeting-recording] are an existing capture surface. Cross-source grants for distinct purposes and stopping already queued work on revocation need their own scenarios under [Decision 25][d25]. |
| [Offer useful help while accounting for uncertainty](specs/situational-awareness/spec.md#requirement-offer-useful-help-while-accounting-for-uncertainty) | The [wake reviewer][wake] may ask for clarification when addressing is ambiguous. Decisions based on uncertain surroundings need the observation authorization and correction paths under [Decision 25][d25]. |
| [Learn transparently within each source's retention settings](specs/situational-awareness/spec.md#requirement-learn-transparently-within-each-sources-retention-settings) | [Temporary Chat verification][temporary] covers the no-write conversation mode. Source-purpose metadata, preference correction and source-specific learning and retention still need cross-surface scenarios under [Decision 26][d26]. |
| [Require separate permission to retain raw recordings](specs/situational-awareness/spec.md#requirement-require-separate-permission-to-retain-raw-recordings) | [Meeting recording routes][meeting-recording] handle saved recordings. A distinct authorized learning path with recording retention disabled or limited to one source needs implementation and device verification under [Decision 26][d26]. |
| [Recognize consenting people and keep personal contexts separate](specs/situational-awareness/spec.md#requirement-recognize-consenting-people-and-keep-personal-contexts-separate) | [Participant voice routes][participant-voice] provide a meeting-scoped surface. Shared-device identity, audience checks, ambiguous recognition and consent withdrawal require separate end-to-end verification under [Decision 27][d27]. |

## Agent interface control

Decision 52 sets the requirements for authorized Web and terminal workflows. [Product decision](decisions.md#52-let-agents-operate-jait-and-guide-the-user-on-screen)

| Requirement | Rust evidence and remaining work |
| --- | --- |
| [Give agents access to every user workflow](../define-agent-ui-control/specs/agent-ui-control/spec.md#requirement-give-agents-access-to-every-user-workflow) | The gateway catalog describes supported destinations. Coverage of named actions, protected steps and denied delegation still needs end-to-end scenarios. [Catalog](../../../packages/gateway-rust/src/tools/catalog.rs) |
| [Separate showing from doing](../define-agent-ui-control/specs/agent-ui-control/spec.md#requirement-separate-showing-from-doing) | Current UI commands are scoped by owner and chat. Delivering guidance to a single selected window or terminal and verifying an authorized edit each need their own integrated scenarios. [UI command dispatch](../../../packages/gateway-rust/src/ws/remote_ops.rs#L1054) · [Owner and session delivery test](../../../packages/gateway-rust/src/ws.rs#L5706) |
| [Keep the conversation usable beside the work](../define-agent-ui-control/specs/agent-ui-control/spec.md#requirement-keep-the-conversation-usable-beside-the-work) | The Web work documents the floating chat panel, draft retention and keyboard shortcuts. The rendered panel needs client verification. [Web guide](../../../docs/mcp-ui-guide.md) |
| [Point to the exact control accessibly](../define-agent-ui-control/specs/agent-ui-control/spec.md#requirement-point-to-the-exact-control-accessibly) | The Web and terminal guide clients define cues for named controls. Reduced motion, keyboard access and narrow terminal layouts need client verification. [Web guide client](../../../apps/web/src/components/app-shell/ui-guide.tsx) · [Terminal guide client](../../../packages/cli/src/lib/ui-guide.ts) |
| [Yield to the user and handle missing targets honestly](../define-agent-ui-control/specs/agent-ui-control/spec.md#requirement-yield-to-the-user-and-handle-missing-targets-honestly) | The current sender queues a command for eligible browser sessions. A display acknowledgment, takeover and rejection of obsolete or unconfirmed steps need a guide-specific exchange between the chosen client and the gateway. [UI command dispatch](../../../packages/gateway-rust/src/ws/remote_ops.rs#L1054) |

## Decision scenarios outside the product spec headings

| Decision | Rust evidence and remaining work |
| --- | --- |
| [Decision 4][d4] and [Decision 10][d10] | [Memory boundaries][memory-boundaries] link the scoped allowed and denied reads. Default automatic capture and a general task-bound exception to a persistent access restriction remain open. |
| [Decision 7](decisions.md#7-give-agents-proactive-responsibilities) | [Agent profile storage scenarios](../handle-agent-profile-storage-exhaustion/specs/agent-profile-storage-exhaustion/spec.md) trace to the shared save adapter and [mounted results](../handle-agent-profile-storage-exhaustion/verification.md#mounted-gateway-results). The full fixture verified rollback, owner denial and explicit retry through the normal gateway paths. Cleanup proposals require a separate authorized operation. |
| [Decisions 8 and 9][d8] | [Tool permissions][tool-permissions] check paths and commands for configured tools, while [chat memory][chat-memory] binds read scope. [Account tool scenarios](../recheck-account-tool-restrictions/specs/account-tool-restrictions/spec.md) cover the current owner policy at dispatch and explicit repair of unreadable settings. The [gateway inspection](../recheck-account-tool-restrictions/verification.md#implementation-inspection) traces the entry points. The [post-read authority scenario](../recheck-account-tool-restrictions/verification.md#project-authority-during-the-final-settings-read) passed in the mounted gateway. The [updated authenticated cases](../recheck-account-tool-restrictions/verification.md#authenticated-dispatch-on-the-updated-gateway) passed on matching inputs, with session-route review drift preventing matrix closeout. Persistent project source restrictions now have [validated scenarios](../enforce-named-project-source-restrictions/specs/project-source-restrictions/spec.md) for native reads, provider and terminal dispatch, and automatic context. The [mounted native read results](../enforce-named-project-source-restrictions/verification.md#mounted-native-read-results) verify the owner-scoped file, listing, queued and scheduled controls. The [mounted search results](../enforce-named-project-source-restrictions/verification.md#mounted-search-results) verify the agent tool, authenticated local search, indexed candidates and restricted ignore files. The [configured instruction checks](../enforce-named-project-source-restrictions/verification.md#automatic-instruction-sources) verify current policy before the native and ACP prompts decode the owner file. The [native edit checks](../enforce-named-project-source-restrictions/verification.md#mounted-native-edit-results) verify that denied patch and checkpoint reads leave the file intact. The [local content and checkpoint checks](../enforce-named-project-source-restrictions/verification.md#authenticated-local-content-scope) cover authenticated text, previews, downloads, review and undo. [Outlook attachment and Git source scenarios](../enforce-named-project-source-restrictions/verification.md#outlook-attachment-source-scenarios) trace the remaining local transfer and version-control reads. Paired and process routes, rule administration and suppression in derived records remain open. The [local Outlook cases](../enforce-named-project-source-restrictions/verification.md#outlook-attachment-source-scenarios) passed on isolated gateway binaries, with matching focused checksums. The full review gate stopped on concurrent review changes. The [local watch cases](../enforce-named-project-source-restrictions/verification.md#local-file-change-notifications) passed after exercising active and independently authorized subscriptions. The [managed skill cases](../enforce-named-project-source-restrictions/verification.md#managed-skill-scenarios) passed on matching inputs. |
| [Decision 11][d11] | [Model routing][model-routing] selects among configured choices. The [provider-switch cases][external-requests] check retained scoped authority. Current policy across all routed providers still needs its own allowed and denied evidence. |
| [Decisions 12 and 13][d12] | [Conversation mode verification][chat-context] records the normal, fresh, isolated and temporary Chat branches. Default handoff history and the response to an implied scope expansion still need their recorded choices. |
| [Decision 15][d15] | [Repository guidance][repo-guidance] requires strict OpenSpec validation before runtime changes and scenario verification afterward. The [validation record][validation] links tracked runs and the per-slice evidence. |
| [Decision 51][d51] | The [profile template][lifetime-template] supplies editable text and starts with scheduled work paused. The [gateway lifecycle verification](../verify-lifetime-agent-profile-lifecycle/verification.md#verified-local-profile-lifecycle) covers a saved edited draft, owner isolation, restart and the pause before a model decision. The returning watch's single resolution still depends on the [offline permission and retention choices][d50] and paired-device verification. |

[chat-context]: runtime-compliance.md#conversation-modes
[chat-edit]: ../exclude-superseded-native-turns/verification.md
[chat-handoff]: ../preserve-gateway-chat-handoff/specs/gateway-chat-handoff/spec.md
[chat-instructions]: ../../../packages/gateway-rust/src/runtime/chat_instructions.rs
[chat-memory]: ../../../packages/gateway-rust/src/runtime/chat_memory.rs
[chat-queue]: ../recheck-chat-queue-authority/verification.md
[chat-recovery]: ../../../packages/gateway-rust/src/runtime/chat_recovery.rs
[chat-settings]: ../../../packages/gateway-rust/src/runtime/chat_settings.rs
[checkpoint-review]: ../expose-native-checkpoint-boundary-in-request-review/verification.md
[compaction]: ../../../packages/gateway-rust/src/runtime/chat_compaction.rs
[completion]: ../pause-unchanged-loop-completion-retries/verification.md
[consent]: ../../../packages/gateway-rust/src/security/consent_executor.rs
[consent-routes]: ../../../packages/gateway-rust/src/routes/consent.rs
[consent-socket]: ../bind-consent-reconnect-snapshot-to-socket/verification.md
[context-budget]: ../../../packages/gateway-rust/src/services/context_budget.rs
[continuous]: ../respect-continuous-chat-call-budgets/verification.md
[creator-binding]: ../verify-creator-thread-binding/specs/rust-gateway-progress/spec.md
[creator-choice]: runtime-compliance.md#decisions-that-still-need-a-product-choice
[d10]: decisions.md#10-let-the-administrator-explicitly-authorize-a-later-read
[d11]: decisions.md#11-choose-models-and-providers-within-user-policy
[d12]: decisions.md#12-preserve-conversation-history-while-adapting-context-to-the-model
[d14]: decisions.md#14-protect-the-user-and-keep-consequential-decisions-under-their-control
[d15]: decisions.md#15-govern-jait-through-the-jait-bible
[d16]: decisions.md#16-own-the-outcome-across-turns
[d17]: decisions.md#17-evaluate-quality-and-cost-over-the-useful-life-of-the-solution
[d18]: decisions.md#18-fix-related-issues-and-track-worthwhile-improvements
[d19]: decisions.md#19-revisit-opportunities-when-they-matter
[d21]: decisions.md#21-adapt-priorities-to-the-users-circumstances
[d22]: decisions.md#22-make-proactive-communication-interactive-across-devices
[d23]: decisions.md#23-make-voice-text-and-visual-interaction-part-of-one-conversation
[d24]: decisions.md#24-support-device-aware-voice-activation-and-optional-ambient-assistance
[d25]: decisions.md#25-use-physical-and-digital-context-to-offer-timely-help
[d26]: decisions.md#26-separate-environmental-learning-from-recording-retention
[d27]: decisions.md#27-make-interactions-personal-on-shared-devices
[d28]: decisions.md#28-let-personal-assistants-cooperate-across-user-boundaries
[d29]: decisions.md#29-federate-independent-gateways-and-support-external-assistants
[d30]: decisions.md#30-manage-execution-until-verified-completion-or-a-genuine-blocker
[d31]: decisions.md#31-keep-conversation-available-during-active-work
[d32]: decisions.md#32-recover-a-gateway-after-data-loss-or-a-move
[d33]: decisions.md#33-match-project-checkpoints-to-the-risk-of-each-change
[d34]: decisions.md#34-choose-between-repair-rollback-and-informed-approval
[d35]: decisions.md#35-turn-verified-experience-into-better-workflows
[d36]: decisions.md#36-govern-autonomous-improvements
[d37]: decisions.md#37-use-judgment-on-reversible-details-and-ask-about-protected-decisions
[d38]: decisions.md#38-unify-approvals-across-chat-inbox-and-devices
[d39]: decisions.md#39-coordinate-decisions-across-agents
[d4]: decisions.md#4-layer-memory-and-let-users-control-access
[d40]: decisions.md#40-preserve-the-depth-of-chats-and-threads-across-collaboration
[d41]: decisions.md#41-synchronize-direct-intervention-across-delegated-work
[d42]: decisions.md#42-encourage-independent-judgment-in-collaborative-work
[d43]: decisions.md#43-require-a-comprehensive-audit-before-retiring-typescript
[d44]: decisions.md#44-separate-rust-cutover-from-permanent-typescript-retirement
[d45]: decisions.md#45-assess-rust-through-two-weeks-of-everyday-use
[d46]: decisions.md#46-stabilize-rust-continuously-during-the-trial
[d47]: decisions.md#47-adapt-monitoring-to-active-work
[d48]: decisions.md#48-deploy-safe-gateway-fixes-automatically
[d49]: decisions.md#49-coordinate-authorized-updates-across-connected-devices
[d50]: decisions.md#50-support-offline-work-on-capable-devices
[d51]: decisions.md#51-offer-a-customizable-lifetime-agent-as-a-reusable-template
[d6]: decisions.md#6-give-agents-broad-capabilities-by-default
[d7]: decisions.md#7-give-agents-proactive-responsibilities
[d8]: decisions.md#8-enforce-persistent-administrator-restrictions-across-providers-and-models
[d9]: decisions.md#9-distinguish-access-restrictions-knowledge-suppression-and-deletion
[deployment-handoff]: ../../../scripts/gateway-handoff.mjs
[desktop-update]: ../../../apps/desktop/src-tauri/src/updater.rs
[entry-removal]: ../confirm-native-entry-removal/verification.md
[exact-tool]: ../recover-exact-chat-tool-attempt/verification.md
[external-requests]: ../honor-full-access-external-requests/tasks.md
[file-recovery]: ../protect-newer-project-file-edits/verification.md
[fresh]: ../enforce-native-fresh-chat-context/verification.md
[handoff-authority]: ../../../packages/gateway-rust/src/services/team_handoff_authority.rs
[imap]: ../review-effective-imap-reply/verification.md
[isolated]: ../enforce-native-isolated-chat-context/verification.md
[lifetime-template]: ../../../apps/web/src/lib/agent-templates.ts
[loop-dispatch]: ../../../packages/gateway-rust/src/routes/chat_loop_dispatch.rs
[loop-guard]: ../../../packages/gateway-rust/src/runtime/chat_loop_guard.rs
[loop-progress]: ../../../packages/gateway-rust/src/services/chat_loops/progress.rs
[mail]: ../../../packages/gateway-rust/src/runtime/mail_tools.rs
[maintenance]: ../../../packages/gateway-rust/src/services/maintenance.rs
[meeting-recording]: ../../../packages/gateway-rust/src/routes/meeting_recordings.rs
[membership]: ../../../packages/gateway-rust/tests/binary_project_membership.rs
[memory-boundaries]: runtime-compliance.md#decisions-4-6-and-9-memory-boundaries
[memory-scope]: ../scope-native-chat-memory/verification.md
[memory-sources]: ../preserve-native-memory-sources/verification.md
[memory-tools]: ../../../packages/gateway-rust/src/tools/memory_tools.rs
[migration-audit]: migration-audit.md
[migration-suite]: ../../../tests/contract/README.md
[mobile-consent]: ../../../packages/gateway-rust/tests/mobile_consent_decisions.rs
[model-routing]: ../../../packages/gateway-rust/src/runtime/auto_provider.rs
[native-preflight]: ../../../packages/gateway-rust/tooling/check-native.mjs
[network]: ../../../packages/gateway-rust/src/routes/network.rs
[node-permissions]: ../../../packages/gateway-rust/src/services/node_permissions.rs
[nodes]: ../../../packages/gateway-rust/src/routes/node_pairing.rs
[notification]: ../../../packages/gateway-rust/src/services/notification_delivery.rs
[notification-reconnect]: ../order-notification-reconnect-snapshots/verification.md
[ordinary-failure]: ../notify-ordinary-chat-failures/verification.md
[outlook]: ../recheck-outlook-draft-authority/verification.md
[participant-voice]: ../../../packages/gateway-rust/src/routes/meeting_recordings/participant_voices.rs
[plan-budget]: ../budget-plan-model-reviews/verification.md
[plan-claims]: ../../../packages/gateway-rust/src/services/plan_runs/claims.rs
[plan-retry-binary]: ../recheck-plan-attempt-dependencies/verification.md#authenticated-retry-and-restart-scenarios
[plan-depend]: ../recheck-plan-attempt-dependencies/verification.md
[plan-independent]: ../continue-independent-plan-tasks/verification.md
[question-reconnect]: ../order-question-reconnect-snapshots/verification.md
[question-route]: ../../../packages/gateway-rust/src/routes/user_questions.rs
[question-tests]: ../../../packages/gateway-rust/tests/user_question_requests.rs
[questions]: ../require-owner-for-question-http/verification.md
[queued-attention]: ../suppress-settled-attention-pushes/verification.md
[readiness]: migration-readiness.md
[recent-instructions]: ../retain-recent-instructions-in-chat-checkpoints/verification.md
[recent-projection]: ../retain-recent-instructions-in-native-request-projection/verification.md
[recovery-listener]: ../../../scripts/gateway-recovery.mjs
[recurring]: ../recheck-agent-responsibility-dispatch/verification.md
[repo-guidance]: ../../../AGENTS.md
[request-fit]: ../../../packages/gateway-rust/src/runtime/chat_turn/request_context.rs
[request-source]: ../recheck-saved-request-review-sources/verification.md
[restart]: ../resume-rust-chat-redeploy/verification.md
[selection]: ../approve-reviewed-consent-selection/verification.md
[session-consent]: ../fail-closed-session-consent-persistence/verification.md
[settings]: ../share-jait-agent-settings/verification.md
[skill-apply]: ../../../packages/gateway-rust/src/services/project_skill_proposals.rs
[skill-revert]: ../prepare-reviewed-project-skill-revert/verification.md
[skill-review]: ../recheck-scheduled-skill-review-evidence/verification.md
[skill-test]: ../require-tested-project-skill-revisions/verification.md
[skill-test-route]: ../../../packages/gateway-rust/src/routes/skill_proposals/test_run.rs
[smtp]: ../recheck-reviewed-smtp-authority/verification.md
[steering]: ../../../packages/gateway-rust/src/services/steering.rs
[stop]: ../keep-chat-stops-through-restart/verification.md
[team-goal]: ../confirm-native-team-goal-updates/verification.md
[team-steer]: ../record-paired-team-steering/verification.md
[team-stop]: ../record-direct-team-thread-stops/verification.md
[temporary]: ../enforce-native-temporary-chat-retention/verification.md
[terminal-recovery]: ../reconcile-terminal-work-on-chat-restart/verification.md
[tool-permissions]: ../../../packages/gateway-rust/src/security/tool_permissions.rs
[tool-review]: ../expose-native-tool-sources-in-request-review/verification.md
[undelivered]: ../report-undelivered-chat-steering/tasks.md
[usage-review]: ../label-native-request-usage-basis/verification.md
[validation]: runtime-compliance.md#specification-validation
[voice-tests]: ../../../packages/gateway-rust/tests/binary_voice_assistant_ws.rs
[waits]: ../reconcile-saved-loop-execution-waits/verification.md
[wake]: ../../../packages/gateway-rust/src/voice/wake_candidate.rs
[wake-tests]: ../../../packages/gateway-rust/tests/voice_wake_candidate_mounts.rs
[watch-update]: ../../../apps/mobile/android/wear/src/main/java/dev/jait/mobile/wear/WearUpdater.java
[web-reconnect]: ../../../apps/web/src/App.tsx
