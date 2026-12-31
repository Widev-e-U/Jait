## Context
The list route can read a cached inbox or request a provider listing. Both paths use the same authenticated handler.

## Decisions
Use the existing private read wrapper so authentication failures and account errors receive the same policy as successful responses.

## Risks
A live mailbox lookup could contact a provider. Exercise the cached path with a synthetic account and the uncached path with an absent account. Preserve response bodies and status codes.
