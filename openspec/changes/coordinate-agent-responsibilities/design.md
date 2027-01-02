## Context

Saved profiles, team goals and their milestones, deliveries, source subscriptions, work and Threads already persist. Keeping those records authoritative avoids maintaining a second roster or inferring grants from a job description.

## Decisions

- A review schedules a decision. A short transaction claims a generation, and admission checks that generation and current evidence again. Model calls run outside transactions. Timer hints can be lost. SQLite deadlines and periodic reconciliation survive missed hints and restarts.
- On startup reassess ordinary reviews, respecting explicit waits, backoff, stopped work, live activity and recovery. Jobs keep their own schedules. Private source work uses its existing source and permission checks and shares bounded dispatch resources.
- Build a current view of the goal for the responsible owner and the relevant reporting chain. Escalate an unexplained stall once per change. A manager can coordinate delegated work without inheriting the specialist's project privileges. Passive evidence can trigger a decision and cannot create an assignment.
- Keep evidence bounded, scoped to a current goal revision, and separate from instructions. Correlate answers to a real request and recipient. Discard stale generations. Never replay a side effect solely because a Thread ended.
- Track decision time, delay, next review and responsibility in the existing owner-only inspection path. Observe and opt in by team before wider use. A single scheduler owns any given decision. Preserve existing rows on rollback.

A milestone may name prerequisites by zero-based criterion index in its current goal. The team tool rejects cycles and out-of-range references. Omission preserves the list. An empty list clears it. A changed prerequisite signals its dependants, with the current status and bounded evidence available for reassessment. A reply is correlated with the precise team delivery when the task settles, including a result posted before settlement.

Pure manager reviews can reuse the existing coordinator delivery only after its grant checks succeed. Otherwise they can request a decision from the existing owner. No message alone can grant a workspace. Stops on self-check threads persist against the bound agent, room and revision. A replacement goal invalidates old signals.

## Trade-offs

The managed gateway is the local dispatch owner. A bounded fallback check covers changes outside its notification path. Source history is limited to what each authorized connector returns. A synchronization gap must remain visible. Closed clients cannot prevent work, but a stopped host cannot dispatch. Private turns keep their existing feature switch.
