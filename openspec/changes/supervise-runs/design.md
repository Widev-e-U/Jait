## Context
Chat forks already serialize live snapshots alongside writes. Worker activity and message tool cards persist across reconnects.

## Goals / Non-Goals
Reuse those records and support local review. Do not copy external project code or grant extra execution authority.

## Decisions
Use an independent question session instead of injecting a steering message. Only use providers where tool isolation is enforceable. Restrict snapshots to owned records. Derive checkpoints from saved activity instead of racing another model call at shutdown. Preserve failed, pending and unknown results separately. Add bounded numeric request diagnostics without storing extra prompts. Compare material finding data instead of changing timestamps. Use a portable JSON package with SHA-256 digests and offline verification. Hashes cannot establish authorship.

## Compatibility and provider choice
The existing default fork has a read-only tool contract. Keep that contract for old clients and introduce `kind=side` for isolated snapshots. Require a server-returned isolation marker before offering a tool-free answer. The review panel uses the native provider explicitly and never resends a draft to another provider automatically.

## Snapshot and recovery details
Copy user and assistant text plus bounded summaries into side branches. Drop raw tool records and rich segments from both live and persisted rows. Keep historical tool observations visible in the review, but use the latest known execution outcome for recovery guidance.

## Workspace behavior
Keep supervision out of the composer's task and approval stack. Use a compact actions menu on the existing control line. On mobile, use the original visible gap of about 23 CSS pixels between the paperclip and microphone as the reference. Bring the three dots closer to the microphone and keep the same spacing to the edge of Send or Stop. Use centered icons in separate, non-overlapping buttons. Use the standard 16 px icons. Match the approved mobile layout by placing button centers 35 px apart and the last center 29 px from Send or Stop. Keep the 44 px touch height and center the highlight on the dots. Preserve the desktop layout. Keep selector scrolling and the layout without the menu unchanged. Open a single source-scoped pane for review or an isolated ParallelChatPanel. Let the original chat keep running and preserve its draft. On narrow screens show one pane at a time with a back action. Restore focus to the initiating composer or menu on close. Keep the existing read-only parallel action separate.

Send plain side questions directly on explicit submission after validating the frozen branch. Preserve text on failure and never fall back to a normal send. Reopen saved questions by source. Group review into Overview, Evidence and Context with local report controls. Show a loading state, a retry action on load failure and a contextual review action alongside interruption controls.

## Risks / Trade-offs
Retention can remove evidence. Surface missing data and partial provider visibility. Reports can include sensitive output so require a deliberate export. Prefer additive storage and APIs with no destructive migration. Older clients ignore extra fields. Roll back by reverting the readers and writers together.

## Terminal errors
Use fixed public messages in the shared chat and thread error path. Never copy provider or storage details into events. Only embed recovery shortcuts in existing notices or action groups.
