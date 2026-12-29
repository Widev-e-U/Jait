## Approach

Reuse the subscription response header for early body-read and JSON-decode errors after authentication. Keep the existing body limit and error responses. Compare the authenticated endpoint with Fastify's in-memory request injection.

## Rollback

Remove the header application from the two early exits.
