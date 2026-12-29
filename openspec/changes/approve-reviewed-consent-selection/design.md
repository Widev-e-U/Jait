## Context

Consent requests are immutable from creation through resolution apart from their terminal status. Their gateway-issued IDs change when a replacement request is enqueued. The current approve-all paths select requests by pending queue position and can make unscoped decisions. In the native executor, a successful unscoped decision can contribute to tool trust or later approval.

## Goals / Non-Goals

**Goals**

- Bind the user's selection to the exact pending requests they reviewed.
- Apply current ownership, eligibility and aggregate checks before any claim.
- Finalize one-time decisions through the existing queue and persistence path.

**Non-Goals**

- Add a new consent inbox, client behavior, prerequisite graph or cross-session selection.
- Change the operation of legacy approve-all, consent defaults, tool trust or permission modes.

## Decisions

1. Use the immutable consent request ID as the first reviewed revision token. Publish it explicitly along with batch eligibility for prompts admitted by the gateway as batch-safe. A replacement gets a new identity and revision. If editing a pending request is introduced later, it must also mint a fresh revision.
2. Add `POST /api/consent/reviewed-batch` with `sessionId` and an array of `{requestId, revision}` entries. Reuse the gateway's authentication, bounded request body, blocking lane and existing leased-batch size bound. Require unique request IDs. Reject unknown fields that could be mistaken for a standing grant. Preserve GET routing for individual consent IDs.
3. At enqueue, the mounted native executor certifies eligibility only for an owner-scoped direct interactive chat's native `messenger.status` call with valid arguments. This operation already asks for consent and reads fixed connection metadata from the owner's cache. It returns no room or message contents. It does not navigate, issue external requests, consume a provider quota, launch jobs or mutate state. The live Messenger service checks current owner access and cancellation again before reading. Never derive eligibility from a tool name or low risk alone. In particular, legacy bridge fallback, room and message contents, fetches, external tools, delegated and scheduled work, individual-only consent and unknown effects require separate review.
4. After the host acquires the session ownership lease, classify the explicit entries under one manager lock. Check the reviewed revision, session and principal binding, pending status, expiry, cancellation and gateway certification. Use the existing approval limit and existing tool-admission permits for these already-admitted checks. Only the certified local read class can be combined. If the remaining selection cannot be certified safe as a group, withhold that combination before creating any claims and explain the constraint. Claims can still be made for eligible remaining entries after stale, duplicate-action or individual-review outcomes have been accounted for.
5. Use `ApprovalScope::Once` and the existing post-lease finalization, audit and pending-view signals. A concurrent cancellation or earlier claim gives an unavailable outcome. Retry must not fire a second decision. For unknown or foreign entries use the same unavailable outcome and disclose no request metadata. A decision outcome reports consent resolution. The originating tool reports execution and any later permission denial separately.

## Risks / Trade-offs

- Use live queue identities. After restart, an old selection cannot approve a replacement prompt.
- The initial native operation has no cross-action budget cost beyond its existing bounded admission and serialized cached read. Additional action classes need an explicit combined-effect and resource policy before they can be certified.
