## Why

[The email authorization requirements](../define-rust-gateway-product/specs/action-authorization/spec.md#requirement-review-email-by-default) require explicit approval of the actual outgoing message. For an agent's IMAP reply, the review shows the supplied inputs and the resolved mailbox. The IMAP sender can later infer the recipient from Reply-To or From and infer the subject from the original message. The review can omit both values even when SMTP will use them.

## What Changes

- Resolve the final recipient and subject for an IMAP reply through the owned mailbox before requesting approval.
- At dispatch, compare the effective reply against the reviewed values and require fresh review if it has changed or cannot be verified.
- Keep existing account and call authorization, individual consent, provider behavior and direct mailbox controls.

## Capabilities

### New Capabilities

- `imap-reply-review`: Bind agent-initiated IMAP replies to their reviewed recipient and subject.

## Impact

Affects the Rust mail tool reviewer and the IMAP send path. The current review payload carries the effective recipient and subject through its existing fields. Provider-managed replies, editable drafts and draft exceptions are tracked under [decision 14](../define-rust-gateway-product/decisions.md#14-protect-the-user-and-keep-consequential-decisions-under-their-control).
