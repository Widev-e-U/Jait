## Why
The web client now uses POST /api/email/draft. Existing draft tool checks do not prove that the HTTP route protects another user's mailbox.

## What Changes
Verify access denial and input validation in the isolated gateway binary. Map only the passing test and retain every existing mapping. No live mailbox or provider access is needed.
