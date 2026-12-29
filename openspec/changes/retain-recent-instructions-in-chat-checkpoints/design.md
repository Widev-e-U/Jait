## Context

The native compaction planner walks persisted user prompt boundaries to select an older prefix. It can currently continue through the last prior prompt and compact everything before the current prompt. The generated summary may omit user wording. The deterministic fallback also lists only a bounded number of extracted tasks. A durable checkpoint then uses its first retained prompt as the replay anchor.

## Goals / Non-Goals

**Goals**

- Keep the immediately preceding source-backed user turn verbatim in newly generated native checkpoints so its corrections are available during replay.
- Fit checkpoints to the selected model with the existing savings and capacity checks.
- Continue to use the original transcript as the source of exact messages.

**Scope**

- The native gateway-owned chat model and newly generated durable checkpoints.
- The latest prior prompt and subsequent messages in the original sequence. Selection of older pinned or suppressed information remains a separate context-control requirement.

## Decisions

1. Select the most recent valid stored prompt boundary before the current prompt as the latest permitted cutoff. Include that boundary and its following messages in the retained suffix. If there are no older complete turns to summarize, decline compaction.
2. Keep the original retained prompt ID as the durable anchor. The existing replay loader enforces its owner and history boundaries.
3. Include the retained suffix when applying model capacity checks, alongside checkpoint text and the existing schema and system cost accounting. When it cannot fit, leave the durable checkpoint as it was and let existing request admission handle the limit.
4. Verify generated and degraded summaries with the same retention rule. The retained wording stays in the source messages with the original role and attachments.

## Risks / Trade-offs

- A large recent turn can reduce compaction savings or prevent a new checkpoint. Existing request projection and capacity errors continue to govern the live request.
- Previously generated checkpoints retain their original anchors. Authorized history remains available to recover wording they omitted.
