# Design

Keep the extra authority check on one prepared IMAP mailbox write for a reviewed email_send. Carry a callback bound to the existing tool authorizer, session, user and reviewed mailbox. Read the owned account again, including signature settings, and recheck tool authorization. Return a fixed denial if either lookup fails or no longer matches. Tool parameters cannot provide this callback.

After server address pinning, require a successful check before submitting the prepared message to the SMTP host. Pass the same check explicitly through the gateway host to the native implementation. Retain the native transport authorization, socket deadlines, cancellation and send journal. Recheck before the envelope after authentication and before content after the envelope exchange. Drop the socket on denial. A check cannot recall bytes already sent. Do not retry uncertain outcomes, hold a database lock across network operations or turn a successful send into a failed one on later revocation.

Use the existing personal review fixture with a controlled resolver and recording SMTP host. Change authority during resolution after approval, verify no submission and retry only through new review. Exercise late denial with an in-memory wire and inspect the native forwarding path. Leave provider-managed reply recipients and editable outbox controls to separate changes.
