## Current behavior

The transcript decides when to mount the floating browser. A running action can precede the gateway session, which is fetched on mount and reconnect. A successful tool transport can also contain a negative browser result. Neither a tool name nor a document URL proves that a live viewer exists.

## Decisions

- Interpret explicit unavailable results consistently in the tool row and in browser selection. Preserve earlier valid activity in the same turn.
- Treat a matching live gateway notification as browser activity even if row delivery lags. Use the existing authenticated session and viewer grant. Do not fetch on every text update.
- When a browser action finishes after an empty or starting lookup, reconcile the session without remounting a connected viewer. Preserve the current chat's manual size and newer ownership decisions.
- Keep an absent viewer out of the way. Preserve recovery for real stopped project sessions and never reopen a public URL automatically.

On returning to a conversation, prior browser activity can prompt a read-only check for the current viewer. An ordinary follow-up in the same open chat still hides the old overlay. Do not mount a viewer from historical page data during this check. Respect the responsive toolbar, including actions in the overflow menu.

Resolve the display location before the viewer requests access. Attaching the same viewer in chat and then moving it to the desktop workspace would create a second connection. A manual project restart can use the gateway's saved start settings when the chat has no remembered address. Only reopen a page if there is an address to send.

## Verification

Use the reported result shapes and a phone-sized Playwright chat with controlled gateway responses. Check both arrival orders, other chats, missing sessions and the existing user takeover and recovery tests. Use only sample data in screenshots.
