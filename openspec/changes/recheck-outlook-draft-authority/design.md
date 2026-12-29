# Design

Carry the reviewed snapshot together with a single-use asynchronous authorization check from the personal mail tool through the mailbox service to the Outlook operation. The check captures the original execution context and approved account. It is created by the gateway and cannot be supplied by a tool argument. Reuse the current account lookup and personal mail authorizer. A missing approval or failed lookup must prevent submission.

The provider client still reads the latest draft, including attachment metadata, with the original account and bounded pagination. Compare with the exact approval first. Await the deferred check only for an unchanged draft. No other provider interaction belongs between this check and the send request. Keep the existing timeout and cancellation around the entire operation. No database lock spans a provider request. Changes after handoff cannot recall a send. Preserve the existing no-retry behavior.

Exercise the real operation with an in-memory Graph transport that can observe the last attachment lookup. In the authenticated gateway test, change the isolated database from the mock provider while it serves that lookup. Inspect pending approval, recorded writes, renewed approval and error disclosure. Never contact an external mailbox.
