## Approach
Set Cache-Control in the success branch of the trust list handler after authentication and database access. Compare the offline reference handler with stubbed trust state. Exercise the binary against a temporary database before and after creating a fixture entry via reset.

## Risks and rollback
Preserve gateway-wide access for authenticated users. Keep errors and mutations unchanged. Removing the success header restores prior cache behavior.
