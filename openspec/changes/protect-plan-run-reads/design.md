## Approach

Use the shared response middleware so errors from the authentication extractor are covered too. GET and HEAD receive a private no-store policy in the absence of an explicit policy. POST handlers keep their response headers. A single router-level rule covers authenticated templates and the four run views.

Use an isolated gateway, an inert saved run and a local fixture repository with no remote. Compare the retired handlers and their authentication hooks in memory with fake orchestration results. The comparison is limited to the storage directive. Keep existing access statuses, body structure, lifecycle tests and private-event exclusions.

The base image does not include Git. Add the exact plan-run privacy case to the existing list of local Git fixtures and to the corresponding strict allowlist test. The runner must reject a changed copy and omit Git from other cases. Keep the executable read-only, the root read-only, writable storage non-executable and external networking disabled.

## Verification

Record the failure before adding the policy. Check the owner, a second user and a signed-out reader, including bodyless HEAD and unchanged saved state. Check that the middleware leaves a harmless POST unchanged. Review source hashes and segregate the native and contract gates.
