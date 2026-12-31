# Keep chat open across Jait Web

Open a signed-in Web chat. In the sidebar’s workspace tools or the mobile menu, choose **Keep chat open**. Look under **More workspace tools** if the sidebar is short. Pick a page from **Open beside chat**. Your conversation shrinks into a floating panel. Use the same picker to switch pages or return to chat. **Close** leaves this mode. This works without an agent connection.

While chat stays open, page shortcuts and links to pages or Settings tabs open beside it. For example, follow **Email settings** from Email to reach **Mail & Calendar** without changing your chat address or saved Settings tab. Links to a specific conversation, record or search keep their usual destination. Use your normal browser shortcut to open a link in another tab.

The panel holds the original messages and draft. On narrow screens it starts minimized and reserves room below the page. Use the message icon to reopen chat. The default **Shift+Escape** shortcut reopens chat and focuses the composer. On wider screens, use the arrows to switch sides. The pin keeps chat in place. Otherwise chat can move aside when you tab to a covered control. The Threads view shares the thread list while the original chat keeps its composer. Open a thread yourself to enter its full workspace.

## Try it locally

The optional agent controls still require a localhost development build. Run `node tests/e2e/ui-guide-smoke.mjs` from the repository root to exercise the MCP server with Chromium and the real terminal settings selector. The smoke test uses a sample chat with Calendar and Settings. The full-app browser tests in [ui-guide.spec.ts](../tests/e2e/ui-guide.spec.ts) cover every Web page with fixture data and an isolated socket.

## Pair an agent

Use one trusted local MCP host and one Jait chat per client. The process that starts the server owns control of the paired clients. Pair only the agent you intend to use. The key authenticates a client to the local server. It is separate from your Jait credentials.

1. Generate a fresh 64-character lowercase hex key with `openssl rand -hex 32`. Put it in the local MCP host's secret environment as `JAIT_GUIDE_KEY`. Keep it out of prompts and source control.
2. Add a standard input/output MCP server to that host with command `bun`, argument `scripts/ui-guide.mjs` and the repository root as its working directory. Ensure the host passes the variable to the server. Use the default loopback port 17846. Pair only after that server starts successfully.
3. For Web, open an existing signed-in developer chat on a localhost or 127.0.0.1 development build. Press **Alt+Shift+G** and enter the key. Look for **Jait**, **Pause** and **Stop**. If the toolbar does not appear, check the key and port and close any other paired Web client.
4. For terminal chat, pass the same key in the local CLI environment and run `bun packages/cli/src/index.ts` with your usual authenticated setup. Enter `/guide` and wait for the connection message. Both clients can connect at once.

## Ask the agent to steer

Try “Show me the next-month arrow on my calendar. Leave the month alone until I ask.” The agent should call the following tools in order.

| Tool | Arguments |
| --- | --- |
| `ui.inspect` | `{"surface":"web"}` |
| `ui.navigate` | `{"surface":"web","target":"calendar"}` |
| `ui.inspect` | `{"surface":"web"}` |
| `ui.show` | `{"surface":"web","target":"next"}` |
| `ui.move` | `{"surface":"web","target":"left"}` |

On Web, chat shrinks into a floating panel as the page opens. Moving between pages keeps the same draft and panel position. Use `ui.move` with `minimize` or `restore` to change the panel size. A pin blocks agent moves. Use `ui.navigate` with `chat` to expand the conversation without disconnecting. Stop and Escape disconnect immediately. Reduced motion uses a fade. Browsers without view transitions fade the incoming view.

Navigation mounts the requested view. Its controls may still be loading. Inspect the returned targets before using them. On “Now advance a month” call `ui.activate` with `{"surface":"web","target":"next"}` and check the returned month. If a call times out, inspect before retrying. Never repeat an uncertain activation blindly.

For terminal chat use `ui.navigate` with `{"surface":"tui","target":"settings"}`, then `ui.show` with `{"surface":"tui","target":"model"}`. Activation hands the picker to the user. If no provider is selected, the CLI may ask for one first.

## Take over

Click, scroll or type on the guided page to pause. Picking a different page yourself also pauses the guide. You can still type in chat. Choose **Resume** to continue. **Stop** or Escape disconnects the agent. If you have edited a page, it stays open under your control. Finish your edits before leaving. The agent cannot navigate or activate controls while that page has edits. A pending approval ends agent control. Only you can respond to the approval. In terminal chat press Escape or use the selector yourself. Use `/guide` to pair again. Stop the MCP host and discard the key when finished.

## What an agent can show

`ui.inspect` lists the catalog pages and the targets available in the current layout. A control may appear only after loading data, connecting an account or opening a section. Use `ready` and `targets` to check. The `labels` map describes those controls without reading their content. The `highlighted` and `selected` fields identify the current cue and selected control when available. A target can be highlighted without being in `actions`. A named action calls the same navigation handler as the corresponding control. Never infer permission to perform an action from a request to show it.

| Page | Examples to show | Examples to activate |
| --- | --- | --- |
| Chat | composer, attach, voice | User controls the composer |
| Messenger | homeserver, search, connections, filters | all, unread |
| Agents | new-agent, self-checks | graph, list |
| Threads | list, refresh | more, fewer |
| Pull Requests | setup, repository | open, closed, merged, all |
| Todo | search, repository, history | list, board, calendar |
| Email | setup, account, folders, search, compose, settings | User chooses the mailbox and messages |
| Calendar | source, refresh | previous, next, today, list, month |
| Memory | search, add | memories, meetings, projects, threads |
| Jobs | new-job, refresh | previous, next |
| Network | resource, checks, refresh | nodes |
| Settings | search | general, voice, api, browser, tools, extensions, skills, email, channels, nodes, shortcuts, usage, activity, changelog |

This covers all top-level Web pages with selected controls. Private values, agent creation, approvals, arbitrary input, form submission and permission changes are outside the guide. Server pairing remains separate from the managed gateway. Terminal controls are unchanged. Agents can select the provider, model, effort and mode rows. Where available, folder, session and background rows can be shown only.
