## Context

The turn coordinator projects requests that exceed the configured budget. Its older-turn reduction finds a substantive prompt, which can resolve to the current prompt itself. When the provider observes a smaller limit, its independent request projection can remove all older user messages. In either case the previous instruction can disappear even after durable compaction preserved it.

## Goals / Non-Goals

**Goals**

- Preserve the latest authorized prior prompt and the current prompt through native model budgeting and provider size retries.
- Protect their original content, role, order and attachments while enforcing request and model limits.

**Scope**

Native gateway-owned chat requests and their existing size retries. Context controls for older pinned or suppressed information and model-selection authorization have separate requirements.

## Decisions

1. Use the existing source-backed prompt boundaries that survive the authorized replay and checkpoint load. Track the prior prompt through those offsets and through projection. Keep the prompt boundary as internal metadata.
2. Apply the same retention rule to the normal request and the provider's narrower retry. Keep existing handling for evidence excerpts, matched tool calls and results, tool schemas, system instructions and current-turn steering.
3. When those reductions still leave too little room for the protected prompts, return the existing request admission error. Maintain the existing behavior for requests without an eligible prior prompt and providers that own their context.

## Risks / Trade-offs

- Keeping both prompts may reduce how much older evidence fits. An authorized evidence reference can still support retrieval when its shortened result is present.
- Earlier rejection can occur when a large prior instruction leaves too little capacity. Using the established capacity response makes that limit visible to the user.
