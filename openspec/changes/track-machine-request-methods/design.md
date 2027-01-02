## Decisions

Use the inventory's existing exact method table for the two client paths. Preserve the client-only classification and the original action-site review. A missing method must stay visible even when another handler uses the same path.

Use two disposable users and a paused gateway entry in an isolated test database. Exercise listing, saving, rejecting another user and rejecting stale actions. The fixture has no credentials, approved commands, remote targets or maintenance work. Use the existing offline runner without network access.

## Verification

Record the requests made by the typed client against a fake transport. Confirm that the old inventory omits POST /api/machines. Check the corrected inventory against the recorded methods and the production binary. Map only passing cases. A new client contract without a comparative TypeScript gateway behavior does not earn green credit.
