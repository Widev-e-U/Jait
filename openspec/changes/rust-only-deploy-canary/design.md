## Approach
Delete the fallback probe at the shared staging step. Keep the existing Rust probe before publication or during restart and keep rollback assets available.
Use shared static package validation for Rust deployments so verification never executes fallback modules.
