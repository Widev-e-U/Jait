## Context

The mail reviewer already pins the owning session, account, original tool input and signature settings. The IMAP client's send method reads the referenced message and derives recipient and subject just before constructing its SMTP message. The original IMAP read checks the selected folder, UID validity and message ID under existing content limits.

## Goals / Non-Goals

Show the effective IMAP reply destination and subject before approval and require the SMTP message to match. Keep the existing meaning of supplied To, Cc, Bcc, body and subject. The slice uses the existing interactive review and leaves provider-managed replies and editable drafts to their own changes.

## Decisions

1. Reuse IMAP reply preparation in review and dispatch. Resolve the original from the same authorized mailbox and apply the same validation, Reply-To and From fallback and subject prefix as the SMTP path. Expose only the effective To and subject from this lookup in the existing preview.
2. Keep the reviewed values inside the existing bound effect. Recheck account, tool authority and the effective reply at dispatch. Compare against the values that the same preparation supplies to SMTP. Return a review-required response on mismatch before invoking SMTP. A missing, inaccessible or changed-identity source cannot supply a valid reply.
3. Exercise the normal mail review and dispatch path with a controlled mailbox. Check a reply whose values are inferred, unchanged explicit reply fields, changed or unavailable originals, and user cancellation. Observe the actual SMTP call through the existing host seam.

## Risks / Trade-offs

Review adds a bounded read of the referenced IMAP message. The existing dispatch still resolves and validates the message again so the approval cannot cover an unseen recipient or subject. Keep SMTP and all other writes outside the review phase.
