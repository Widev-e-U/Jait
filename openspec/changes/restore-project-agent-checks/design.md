## Context

The private runner can enforce zero tools only on the built-in provider. Project checks have a separate authorization boundary. Historical blocks prevent neither private nor project checks when the underlying work ended.

## Decisions

Use the existing owner and hierarchy lookup. Only consider an active goal in an owned local project with a matching workspace. Bound decision evidence and keep direct messages out of project worker prompts. Use the existing team workspace resolver and supervised thread admission. Revalidate profile, project, assignment and workload before saving and at launch. Never relax a tool restriction for an external provider. Preserve source permissions on fresh goal follow-ups without rewriting past grants.

## Risks and rollback

Recheck state after asynchronous decisions and workspace preparation to prevent duplicates or stale work. A timer or interruption cannot authorize work. Keep live execution disabled during fixture tests. Deploy through the existing verified local controller only with a safe activation choice. The prior version can read the stored state.

## Project reviews

Follow the [Bible](../../JAIT-BIBLE.md#keep-the-assistant-and-the-agents-distinct) and decisions [7, 20 and 41](../define-rust-gateway-product/decisions.md#7-give-agents-proactive-responsibilities). The gateway records a reason to check. A saved agent decides if anything is worth doing. A Thread executes authorized work. The original owner remains responsible for verification.

Migration 102 adds agent_project_reviews with an indexed due time and one pending record per owner, agent and room. Only store identifiers, goal revision, reason, token, retry count and time. Replace the token when new evidence arrives so an earlier decision cannot swallow a later change. Use a short database check for due items and keep the slower startup and periodic reconciliation. No new long-lived model sessions. Existing team reviews and executable deliveries have priority. Busy work defers a review. Bound retries on unavailable decisions. Explicit stops stay passive. Rollback can leave the additive table unused.

Check current status for assignments in this goal rather than trusting stale free text. Treat outcomes as evidence only, never restart an interrupted worker from that evidence. Exclude private activity, raw failure details and peer prompts. A changed assignment, goal, provider, pause, recovery or active work invalidates a decision before it starts. A saved follow-up only authorizes another decision.

### Product and engineering evidence

[Dots](https://openai.com/index/introducing-dots/) and [Muse](https://about.fb.com/news/2026/09/introducing-muse-personal-ai-agent/) demonstrate ongoing help and scoped action. Neither documents its internal wake-up algorithm. [Paperclip](https://docs.paperclip.ing/guides/projects-workflow/routines/) and [Claude Code](https://claude.com/resources/articles/introducing-routines-in-claude-code) combine scheduled duties and specific events. [OpenClaw](https://docs.openclaw.ai/automation) separates one-shot jobs from ongoing checks. [Temporal](https://docs.temporal.io/durable-execution) and [GitHub](https://docs.github.com/en/webhooks/using-webhooks/best-practices-for-using-webhooks) informed the choice to persist pending work and identify duplicate events. The timing and storage choices here are local design decisions.

### What the comparison changes

I have high confidence in using specific events for prompt action and persistent timers for delayed decisions. The commercial assistants document the user experience. The workflow engines document how to implement it reliably. The precise timings are estimates and need measurement under real load.

Paperclip makes idle checks optional, while OpenClaw supports explicit periodic automation. Jait already has saved adaptive rules and periodic checks, so it retains a slower safety review. OpenClaw also requires a user choice for conversation reminders. Jait's project follow-up belongs to the existing assignment and cannot create a reminder for the user, disclose content, or authorize a new task. A later wake repeats the permission check.

### Operational trade-offs

The queue is local to the gateway. A small database query checks the next 16 eligible event or follow-up records every five seconds, allowing a two-second window for related writes to settle. This introduces a short delay, avoids one model request per notification, and recovers pending reviews after a restart. Checks run serially within this queue. Expensive decisions may delay the next item. The configured periodic sweep and the queue share per-agent reservations. A pending review can be delayed by other work. Ordinary team delivery, responsibility events and scheduled jobs retain their existing mechanisms.

After activation, measure time from assignment change to review, duplicate runs per assignment, retries and cost per verified result. An idle or waiting decision needs no execution Thread. The isolated checks establish behavior under controlled timing. They cannot establish production latency, savings or completion rate.

### Reassignment during a pending review

Compare the previous and current sets of owners of actionable milestones in the transaction that updates the room. When an owner leaves that set, retire their obsolete review. Preserve other owners' timers. Members with adaptive rules can still assess their sources on the next scheduled check. Keep private chat, unrelated thread titles and raw errors out of the project decision and execution prompts.
