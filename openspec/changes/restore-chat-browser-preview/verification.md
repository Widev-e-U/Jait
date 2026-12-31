# Chat browser verification

The original chat showed a successful check even though the browser reported that it needed a shared, non-secret preview. A live viewer could also be missed when the browser became ready before its tool row appeared or after the chat's first lookup.

## Before and after

I ran the same six Chromium cases in `tests/e2e/chat-browser.spec.ts` and `tests/e2e/chat-browser-recovery.spec.ts` against two copies of the renderer. The original code came from Git in a disposable copy with the same test fixtures. The working tree stayed intact.

| What the check exercises | Original renderer | Updated renderer |
| --- | --- | --- |
| Check reported unavailable inside a successful tool result | One blank panel instead of zero | Zero panels and a failed check in both the group and the row |
| Empty session lookup | One blank panel instead of zero | Zero panels, then one viewer when the chat receives its ready event |
| Browser call starts before a session exists | No guide page appeared | One viewer after the action completes, even without an event |
| Session becomes ready before the tool row arrives | No guide page appeared | One viewer, with an unsaved field preserved when the row arrives |
| Desktop chat entry and return | Two access requests on entry instead of one | One per attachment, no automatic restart from history |
| Owner restarts a stopped project browser with no saved address | Sent `/api/preview/reopen` without an address | Sent `/api/preview/restart` and displayed the returned page under user control |

All six failed [on the original](../../../.jait/artifacts/chat-browser-render-01a2caf8/comparison-before.log) and [passed on the fix](../../../.jait/artifacts/chat-browser-render-01a2caf8/comparison-after.log). The first return test also [caught a missing viewer](../../../.jait/artifacts/chat-browser-render-01a2caf8/restore-before.log) after leaving the conversation. A desktop run [isolated a second access request](../../../.jait/artifacts/chat-browser-render-01a2caf8/reentry-grant.log) when the window moved to the workspace.

Run the six cases from the project root using the existing Chromium installation.

```bash
PLAYWRIGHT_BROWSERS_PATH="$PWD/.jait/artifacts/e2e-browsers" \
  tests/e2e/node_modules/.bin/playwright test \
  --config tests/e2e/playwright.ui.config.ts \
  chat-browser.spec.ts chat-browser-recovery.spec.ts \
  --project chromium --workers=1 \
  --grep 'live browser discovery in chat|returning to a chat recovers|a stopped browser can be restarted'
```

## Other checks

- [292 web tests passed](../../../.jait/artifacts/chat-browser-render-01a2caf8/unit-final.log). The selector and tool row [originally accepted the refusal as success](../../../.jait/artifacts/chat-browser-render-01a2caf8/unit-before.log). Their [focused checks](../../../.jait/artifacts/chat-browser-render-01a2caf8/scope-after.log) also cover a successful page extraction that contains an unavailable item.
- [42 Chromium checks passed](../../../.jait/artifacts/chat-browser-render-01a2caf8/browser-regressions.log) with local pages and controlled gateway replies. These covered consent, privacy, screen sizes, preserving drafts, ownership changes, keyboard input, handoff and connection recovery.
- [The production web build and sample rendering passed](../../../.jait/artifacts/chat-browser-render-01a2caf8/production-ui.log). The shipping chat and noVNC viewer displayed pixels from a local example page through a test server. The test checked four pixel positions and counted one connection per layout, including minimizing and restoring the phone viewer. The [mobile](../../../.jait/shots/chat-browser-render-mobile.png), [minimized](../../../.jait/shots/chat-browser-render-minimized.png), [desktop](../../../.jait/shots/chat-browser-render-desktop.png) and [unavailable](../../../.jait/shots/chat-browser-render-unavailable.png) screenshots contain sample data. The user's private browser was never captured.
- [Web type checking passed](../../../.jait/artifacts/chat-browser-render-01a2caf8/typecheck-final.log). [Lint, hook rules, artifact paths and strict OpenSpec validation](../../../.jait/artifacts/chat-browser-render-01a2caf8/static-validation.log) passed with two existing control-character warnings in the terminal output formatter.

An earlier [broader run](../../../.jait/artifacts/chat-browser-render-01a2caf8/browser-nearby.log) included a cursor animation test that imports the retired TypeScript gateway. It observed one pointer move where it expected at least ten. The repository excludes retired gateway tests. I left that code unchanged and excluded the case from the 42 frontend checks. The running gateway was not restarted or deployed.
