# Design for guided use of Jait

## One action, two ways to help

Extend the [capability catalog](../../../docs/capability-catalog.md) and [named destinations](../../../packages/shared/src/jait-destinations.ts) so an agent can identify a view, the exact item and the control within it. Keep navigation, highlighting and the underlying action separate. A page link alone cannot report what appeared. Replaying clicks or keystrokes depends on layout and focus. A named action lets either client use its own controls and the gateway enforce the same rules as a direct request.

For each step, return the outcome, a brief explanation, the permitted target reference and any safe next action. Distinguish a visible control from a completed change. If an account disappears, clear the highlight and explain why the step stopped. Never select the next row by position.

For example, resolve `email.signature` for the work account. “Show me” reveals the field, leaves both signatures untouched and keeps a draft in chat. “Use this text for my work signature” can invoke the authorized save for that account and verify the saved value. A later “Where do I turn it off?” moves the highlight to **Automatically include this signature** without toggling it.

## One conversation in one view

During guidance, address only the selected client, session and active step. The [current gateway delivery path](../../../packages/gateway-rust/src/ws/remote_ops.rs) can reach several clients. A guide needs a reply from the intended client that the specific target is visible. Ignore late replies and queued steps after takeover. Recheck state before retrying an uncertain action.

The Web client places the same conversation beside the target. An ordinary modal traps focus, so use a non-modal panel. Let the client choose a free position, honor a pin and dock or collapse on small screens. In the terminal, present the same step as a marked row, a short explanation and a key to return to chat. Keep a real confirmation dialog in charge of focus.

## Compatibility

Use additive, capability-checked messages. Keep existing links and ordinary keyboard navigation working. For example, [opening a signature link](../../../tests/e2e/email-workspace.spec.ts) deliberately focuses the field. A guided highlight must leave the user's typing alone. Where a client cannot guide, give a verified link or named steps and report the gap. This design needs no stored guide history or database migration.

## Future implementation

These steps need separate implementation and verification.

1. Map Web and TUI controls to stable targets in `packages/shared/src/capability-catalog.ts` and `packages/shared/src/jait-destinations.ts`. Specify permitted state, actions and results in `packages/shared/src/types/message.ts`. Test missing and protected targets.
2. With those definitions, add delivery to one chosen client for guided steps in `packages/gateway-rust/src/ws/remote_ops.rs`. Preserve existing state synchronization. Check authority, revocation and stale replies in the Rust gateway.
3. In parallel with step 2, add the floating chat and target highlight through `apps/web/src/App.tsx` and `apps/web/src/hooks/useUICommands.ts`. Test a guided signature edit, panel placement, focus and takeover in `tests/e2e/email-workspace.spec.ts`.
4. The terminal work can also start after step 1. Guide the model choice in `packages/cli/src/lib/chat-tui.ts` and `packages/cli/src/lib/provider-selector.ts`. Test narrow terminals, no color, cancellation and draft restoration.
5. Connect both clients to the gateway. Verify the scenarios, inspect the rendered experience and apply the same checks to each remaining workflow. Track outstanding gaps in the [product decision record](../define-rust-gateway-product/decisions.md).
