## Approach
Reuse two fixture users and the local SQLite account in the email route test. Compare a foreign account with a nonexistent one using the review action. Exercise owner validation with an incomplete request before any provider call.

## Scope
Keep the sandbox, authentication, account checks and provider implementation unchanged. The mapping establishes denial and validation behavior only. It gives no credit for sending, editing or successful provider operations.
