## Context
Both gateways currently require revalidation but permit storage.
## Decisions
Add private and no-store only after authentication, membership checks and snapshot filtering.
## Risks
Keep no-transform and no-cache, verify filtered snapshot delivery and stream termination upon revocation.
