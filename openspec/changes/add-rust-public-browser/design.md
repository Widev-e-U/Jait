## Context

The managed preview launcher isolates the selected browser from host networking and exposes a private display and control pipe. A loopback-only relay connects to the selected project origin.

## Goals / Non-Goals

Provide public web interactions in the same chat using the existing authenticated live viewer. Keep private profiles, local process launches, debugger endpoints and project port registrations out of public sessions.

## Decisions

1. Reuse managed lifecycle and typed ownership with a distinct public origin and relay. Do not extend the local relay or give the browser host networking. A separate TypeScript worker would duplicate consent and add a bridge to every interaction.
2. Use a per-session SOCKS5 relay over the private socket. Resolve and vet destinations before connecting to an approved numeric address. Limit public traffic to web ports, including redirects and subresources. Keep TLS verification in the browser.
3. Require individual URL review, valid session ownership, a non-secret chat and explicit control. Never replace a local or user-controlled session silently. Constrain agent observations to the approved origin. Stop on lost authority or cancellation.
4. Keep the selected engine and the Chrome DevTools Protocol (CDP) pipe warm for repeated actions. Compare against TypeScript using equivalent workloads when available.
5. Match generated role selectors against the same control descriptions used in snapshots. Fail closed on ambiguous actions. Keep the original sharing grant across label selection and review. A bounded task stays on the current origin.
6. Scope public logs to a single sharing interval. A duplicate sharing request keeps the existing grant. A repeated refusal invalidates a pending return of control. Filter requests by their start time, omit URL parameters and clear cached page details on handoff.

7. Select the public engine once from trusted gateway configuration, defaulting to Obscura. Each engine has a fixed image, command and control adapter. New engines must satisfy the same consent, isolated network, capture and private control requirements. Do not select or download an engine based on page or tool input. Do not replay actions on another engine.
8. The Obscura container uses one authenticated, loopback-only browser connection. Its adapter presents the existing private pipe and live viewer socket. Keep all agent traffic, handoffs and visitor network policy under gateway control. Verify that page code cannot access the state used to approve a click. Reject any operation lacking the required isolation.

9. Mark public sessions in owner status, events and browser activity. The web client uses authenticated session state for live access, including takeover and sharing. A public browser has no restartable project process or Chrome DevTools grant. Offer refresh and same-origin navigation, keep its address in memory and require a new approved open after close. Older responses retain their existing preview controls.
10. Show transcript evidence separately from the live display. Profile management and saved workflow metadata do not select a viewer. Ignore failed and foreign calls, clear a closed viewer and suppress page details in private results.

11. Use the registry names and descriptions for browser actions in Settings. Show a distinct display name when present. Wrap tool identifiers and approval details at narrow widths. A newer viewer or owner update takes precedence over delayed responses to earlier actions.

12. A browser action with an explicit parent remains visible beside a script or workflow that cannot display child cards. Preserve its recorded ancestry and keep agent-owned calls inside the agent's card.

13. Preserve individual navigation consent inside workflows. The scheduled job's approval ends at the workflow boundary. A scheduled URL step reports that interactive consent is required. A nested driver error must end the visible action without copying driver details, user input or screenshot content into the transcript.

14. Compare the URL parser's canonical hostname directly with the local container allowlist. Keep this compatibility helper separate from the public destination validator. Only a local container connection can translate a loopback host.

## Risks / Trade-offs

Third-party resources require public networking. Redirects and changes of top-level origin must not silently expand agent access. Unsupported hosts must fail closed. Docker image availability and startup cost require separate checks. Public sessions are transient and share the existing per-owner capacity.
