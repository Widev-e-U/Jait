## Why

Conflicting copies of one inbox message make responsibility evidence depend on their order in the provider response.

## What changes

Reject an inbox snapshot when it contains conflicting projected evidence for an eligible message identifier. Preserve the last accepted cursor so a later valid snapshot can recover.

## Impact

The native email responsibility source uses the existing unavailable snapshot path. The source continues to validate the account and exclude drafts.
