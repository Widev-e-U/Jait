## Approach

Mark responses from the project session list read path private, no-store after dispatch so early denials are covered. Use the existing read transaction for HEAD. Decode query pairs and accept a single status value, falling back to active for absent or repeated values. Leave session visibility to the existing service.

## Verification

Exercise owner, member, revoked and anonymous access with the isolated membership fixture. Compare filtered results against the offline callback. Revert the route changes to roll back without changing stored data.
