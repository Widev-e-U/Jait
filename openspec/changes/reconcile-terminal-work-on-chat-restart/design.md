## Context

The native turn commits its tool batch and emits a tool start before dispatch. A yielded result carries the terminal and execution IDs in the durable tool journal. The terminal monitor can save a settlement independently of the turn. Today startup records missing tool results as unknown, and the restart claimant can start a provider with that warning. The saved-output reader already checks the exact owner and active session.

## Goals / Non-Goals

**Goals**

- Check only terminal work linked by the gateway to the interrupted chat turn.
- Resume with verified settlement evidence or hold the interrupted work when the evidence is insufficient.
- Make repeated recovery checks idempotent and preserve the existing cancellation ordering.

**Non-Goals**

- Reattaching to a shell after restart, restarting a command, or replacing the terminal monitor.
- Reconciling nested code-mode calls, provider-owned tools, or work under a separate Thread. Those dispatch paths need their own identity and evidence review.

## Decisions

- Use the interrupted turn's journal boundaries and gateway-generated execution identity. For a tracked result with an acknowledged execution, obtain the saved settlement through the existing owner, session and execution checks. For an older turn with a start and no matching result or identity, the outcome remains unknown. Match only identifiers supplied by the gateway, never command text or a provider's proposed arguments.
- Decide whether the candidate is ready on the existing database writer when claiming it. Keep the claim conditional on the same recovery row, active session and owner. With an unresolved command, do not consume a restart attempt or dispatch a provider for that pending work. Give the owner a durable explanation through the existing chat error path. Repeated checks must leave one explanation for the same interrupted work, and an owner stop still withdraws the candidate.
- Provide confirmed status and an execution reference through the existing recovery context. The continuation can inspect output through the current authorized terminal inspection route. Keep raw terminal output, commands and secrets out of the new recovery evidence.
- Keep recovery bounded. Treat missing, incomplete or expired evidence as unresolved and preserve existing behavior for an interrupted turn with no applicable terminal work. Keep manual chat access and other sessions available.

## Risks / Trade-offs

- A crash can happen after an effect but before any settlement is durable. An unresolved notice is the available result in that case.
- A terminal can fail after making changes. Settled failure is evidence of the recorded exit or timeout, and the provider still needs to verify effects before attempting another command.
