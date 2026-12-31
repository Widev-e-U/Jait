# Public browsing in the Rust gateway

Use `browser.open` or `browser.navigate` with a public HTTP or HTTPS URL in a non-secret local project chat. Review the URL before approving. The gateway opens a temporary Obscura session by default and shares the live view with that chat. A URL-free `browser.open` inspects the active page. Use `browser.close` to end the session.

## Configuration

On Linux x86_64 and aarch64, the verified Rust deployment bundles the Obscura 0.3.0 rendering engine, its worker, the viewer adapter and their notices next to the gateway. The host needs bubblewrap 0.9 or newer with unprivileged user and network namespaces enabled, system CPython 3.11–3.14, system CA certificates and fonts. The deployment selects the adapter packages for that Python version. A standard public chat browser launches from the bundle with no Docker configuration.

The native launch uses Linux mount, PID and network namespaces. The browser sees its read-only runtime, fresh temporary storage and the private viewer endpoint. Traffic reaches the public network only through the gateway's SOCKS5 relay. A failed native launch reports a browser startup failure. The gateway also supports the configured managed browser below for local project previews, private Chromium profiles and explicit legacy engine overrides.

### Optional Docker setup

For the legacy managed browser, use a Unix host with a prepared local Docker engine. Set both `JAIT_RUST_PREVIEW_DOCKER_EXECUTABLE` and `JAIT_RUST_PREVIEW_DOCKER_SOCKET` to trusted absolute paths. Leave space under the database parent for a private Unix socket. See the [managed browser configuration](gateway-rust-replacement-board.md).

Build the adapter on that Docker engine from the repository root. The [Dockerfile](../packages/gateway-rust/src/security/obscura/Dockerfile) pins the official rendering build of Obscura 0.3.0 by digest. Rebuild the adapter after changing its Python files or click guard.

```bash
docker build -f packages/gateway-rust/src/security/obscura/Dockerfile \
  -t jait/sandbox-browser:obscura-0.3.0-v1 packages/gateway-rust/src
```

Leave `JAIT_RUST_PUBLIC_BROWSER` unset or set it to `obscura`. To explicitly use the former Chromium launcher with the prepared `jait/sandbox-browser:recovery-v3` image, set it to `chromium` before gateway startup. Unknown values fail configuration. The gateway reads this choice at startup and never pulls images, switches engines or replays an action during browsing. Saved profiles and the TypeScript gateway are unchanged.

Managed local project previews always use Chromium, even when public browsing uses Obscura. Prepare the separate [Chromium image](../packages/gateway-rust/src/security/sandbox_browser.dockerfile) on the configured Docker engine if it is missing. This Dockerfile requires no project files in its build context.

```bash
docker build -t jait/sandbox-browser:recovery-v3 - < packages/gateway-rust/src/security/sandbox_browser.dockerfile
```

If the selected browser cannot start in its sandbox, the tool reports a startup failure. Use separate chats for public browsing and a local project preview so each can keep its own approved origin.

## Sessions and privacy

- Approve each navigation, including when full access is enabled. The site can load resources from public web servers. Only a document on the approved scheme, host and port can be inspected. If a site redirects to another origin, request the final URL separately.
- Navigation within the same origin reuses the running browser. Approving a new public origin replaces the shared public session and starts with fresh storage. The new browser has a different ID. Keep unsaved work in mind when changing sites.
- The owner can take control for private steps. While the owner controls the browser, agent tools cannot close it. Sharing again starts a separate network and console history. The agent can see the page you share, so leave private information off that page. JavaScript evaluation requires its own approval for the exact document and is unavailable on project previews or after manual takeover. Page scripts can send information and change website state. Review the full expression.
- Start `browser.task` after opening the desired site. A navigation step that changes the origin stops the task before replacing the session. Use a separately approved `browser.open` for the new site.
- For clicks, use a unique CSS selector, the role selector from a snapshot, or the full label of a visible control. A label lookup checks beyond the first ten snapshot entries. The browser verifies the control again when you approve it. Use a unique CSS selector if labels are ambiguous.
- The browser retains the standard inspection, scrolling, click review, form, wait, task and handoff controls. Linux also supports screenshots and recording under their existing approvals. Network inspection covers same-origin requests, strips query strings and limits body capture. Interactions address the main document. A newly opened tab or a cross-origin frame may require manual intervention.

## Browser in chat

Open **Settings → Tools** and filter for `browser.` to see which actions the active gateway offers. Read the description for each approval requirement. For public sites, use `browser.open`. The Rust gateway starts the isolated browser for you. The TypeScript command `browser.sandbox.start` is unavailable in Rust.

Saved Chromium profiles are separate from temporary public sessions. The Rust `browser.profiles` tool can list, create, rename and select profiles. To configure one, open **Settings → Browser profiles**, choose **Configure privately** or **Web Store**, then choose **Finish setup** when done. The TypeScript `configure` action is unavailable in Rust chat.

An approved public page opens in the chat's browser panel. The panel gets its viewer address from the authenticated session for that chat. The tool card shows the page or action result. Profile settings, saved workflow listings and recording status stay in the transcript without opening a viewer. A screenshot appears in its card. A saved GIF has a **Play GIF** button. An MP4 recording reports the saved project path in its details.

Use **Take control** for private steps and **Share with agent** when the page is ready. The address bar, Back, Forward and Refresh work within the approved origin. **Reconnect browser** reconnects the viewer to the existing session. Public sessions have no project process to restart and no Chrome DevTools grant. After closing one, use a newly approved `browser.open`. Jait does not save the public address for automatic recovery.

A saved workflow still needs a decision for each URL. An approved scheduled job cannot provide that decision. Run the workflow interactively in chat to review the address. Browser steps from a script or workflow appear alongside the parent call. A failed driver operation ends the step with a short message and keeps raw errors and typed values out of the transcript.

## Engine contract

[Browser routing](../packages/gateway-rust/src/runtime/preview_mount.rs) reuses the existing owner and generation checks. The browser has no project mount, host networking, published debug port or persistent profile. Its [SOCKS5 relay](../packages/gateway-rust/src/runtime/public_browser_relay.rs) accepts TCP connections on ports 80 and 443 only, checks all resolved addresses and connects to a validated numeric peer. The browser verifies TLS. Closing the browser drops the relay and stops the sandboxed process.

The [engine selection](../packages/gateway-rust/src/security/sandbox_manager_preview_isolated.rs) binds a fixed image and startup script to the private control pipe and viewer socket. Only the authenticated gateway can access them. A new engine needs a reviewed image and adapter, a configuration entry and tests for the same isolation, session, action and viewer behavior. A page or tool argument cannot name a browser executable.

The optional Docker [Obscura launcher](../packages/gateway-rust/src/security/obscura/start.sh) runs one non-root browser process in a container with a read-only filesystem. The [adapter](../packages/gateway-rust/src/security/obscura/bridge.py) opens one authenticated, container-local Chrome DevTools Protocol connection for the gateway and the [interactive viewer](../packages/gateway-rust/src/security/obscura/viewer.py). The viewer sends changes to the 1280 × 720 display on demand and translates keyboard and pointer input. Clipboard sharing is disabled.

Obscura executes scripts in its own process and [recommends operating system isolation](https://github.com/h4ckf0r0day/obscura/blob/v0.3.0/SECURITY.md#security-model-and-operator-responsibilities). Its [main-frame JavaScript contexts](https://github.com/h4ckf0r0day/obscura/blob/v0.3.0/crates/obscura-cdp/src/domains/runtime.rs#L915-L932) can share globals. The [click guard](../packages/gateway-rust/src/runtime/preview_mount/obscura_click_guard.js) loads before site scripts, captures DOM operations and keeps single-use approvals in a private closure. An absent guard blocks clicks. Treat page-derived text as untrusted. The optional [Chromium launcher](../packages/gateway-rust/src/security/sandbox_managed_preview.sh) runs with `--no-sandbox` and also relies on the container and relay for isolation.

The gateway retains the control pipe. A first open navigates once and then inspects that document. Ordinary control clicks skip the initial fixed delay. Links, submissions and read-only retries keep a settling delay. For sites with asynchronous updates, wait for the intended selector before relying on the result.

## Verification

Run the offline checks from the repository root. The Python adapter tests use Python 3.11 or newer, Pillow and websockets. The engine check requires the prepared image on the local Docker socket and exercises only the empty startup document. It measures the time from container launch to the first browser reply and the time for 20 warm snapshots through the control pipe. This excludes gateway consent, database checks, page loads and site rendering.

```bash
node --test packages/gateway-rust/tooling/preview-inspect.test.mjs packages/gateway-rust/tooling/obscura-novnc.test.mjs
python3 scripts/artifact-retention.py --run browser-ui-check -- node_modules/.bin/vitest run --maxWorkers=2 \
  apps/web/src/lib/{activity-to-messages,app-view,browser-activity,browser-panel-state,browser-window,chat-image-url,conversation-browser,conversation-turn,jait-clipboard,message-stream,no-vnc,pending-approvals,tool-call-body}.test.ts \
  apps/web/src/hooks/useChat.test.ts apps/web/src/components/{consent/action-card,settings/SettingsPage}.test.ts \
  apps/web/src/components/chat/{assistant-body.test.tsx,browser-activity-view.test.tsx,tool-call-card.test.ts} \
  apps/web/src/components/remote/no-vnc-session-view.test.ts apps/web/src/components/prompts/input-prompts.test.tsx
python3 -B packages/gateway-rust/tooling/obscura-bridge.test.py
python3 -B packages/gateway-rust/tooling/obscura-viewer.test.py
python3 -B packages/gateway-rust/tooling/obscura-engine.test.py
bun run test:gateway:batch --lib public_browser --lib preview_origin_relay --lib browser_navigation --lib click_review_is_individual --lib runtime::preview_docker::tests --lib runtime::preview_network::tests --lib runtime::browser_fast_click::tests --lib runtime::preview_mount:: --lib runtime::browser_tools:: --lib runtime::chat_instructions:: --lib services::preview_host::tests \
  --lib routes::browser_screenshot::tests --lib services::browser_profiles::tests --lib routes::preview_proxy::tests \
  --lib runtime::preview_chat::tests --lib browser_workflows --lib browser_handoff \
  --lib runtime::browser_cursor::tests --lib runtime::browser_sessions::tests --lib code_mode_nested_calls_keep_owner_and_turn_limits --lib runtime::consent_ws::tests
```

The native runtime test takes the absolute path to the `obscura` directory staged by the Linux deployment. It starts the real engine with an offline fixture and verifies navigation, screenshot capture, the viewer connection and browser shutdown.

```bash
JAIT_TEST_OBSCURA_BUNDLE=/absolute/path/to/obscura \
  node packages/gateway-rust/run.mjs test --lib bundled_obscura_renders_without_docker -- --ignored
```

The [viewer test](../packages/gateway-rust/tooling/obscura-novnc.test.mjs) decodes synthetic frames with the web client's noVNC code. It checks full frames and partial updates with and without compression. The React tests check how chat selects the panel and renders activity, chained tool calls, errors, handoff prompts and private results. The [chat browser UI fixture](../tests/e2e/chat-browser.spec.ts) also checks the public viewer grant, desktop and phone controls, and takeover during delayed project restarts with mocked gateway responses. To verify the live view, use a shared non-secret test preview with the updated gateway and a prepared image. Check that the page responds to input, stays connected during takeover and disappears on close.

The simulated engine checks the control protocol and requests a blocked loopback address through the real relay socket. It never contacts a website. The [offline inspection test](../packages/gateway-rust/tooling/preview-inspect.test.mjs) runs both gateways’ page scripts against the same simulated checkout. Both found the button, the cookie banner and the embedded frame. The Rust script used 21 viewport hit tests and 4 style lookups. The TypeScript script used 48 and 7. These counts describe the work on this fixture. They do not measure browser startup, rendering or network latency.

Compare cold startup, warm navigation, click and snapshot timings on matching hardware with the same authorized fixture and approval policy. Record both browser versions. Report the median, 95th percentile and failures separately. Keep approval wait time separate from browser work.
