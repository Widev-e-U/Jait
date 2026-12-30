## Approach
Extend the authenticated consent handler's successful read guard to the pending session path. Preserve the existing ownership check before returning any requests. Test the actual pending ID while the local fixture waits for approval and the empty list after resolution.

## Risks and rollback
Scope the change to successful reads so mutations keep their response behavior. Remove the added match arm to roll back.
