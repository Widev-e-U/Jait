## Decisions
Apply response middleware to the detail method router so early authentication and lookup errors receive the same cache policy as persisted results. Preserve the shared handler and storage queries.

## Verification
Compare an isolated Fastify handler using synthetic state with an offline Rust binary using seeded run output. Limit credit to cache policy. Recheck the existing agent status review because its test shares the file.
