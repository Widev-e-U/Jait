# Release, deployment, and Rust migration

## Public releases

Start with the [release procedure](../releasing.md) and [release script](../../scripts/release.mjs). Version changes affect the changelog, interface manifest, and [publication workflow](../../.github/workflows/release.yml). Preview a proposed bump with the script's `--dry-run` flag.

## Local deployment

Start with the [verified local deployment guide](../local-deployment.md). Use `bun run deploy:local --plan` to see the selected gates and `--prepare` to verify and stage without restarting. For changes to build or activation, follow the guide through the frozen snapshot, proof, canary, health, and rollback stages.

## Rust gateway migration

The TypeScript gateway is the production runtime. Use the [replacement board](../gateway-rust-replacement-board.md) for the cutover dependencies and current readiness decision.

| Question | Source of truth |
| --- | --- |
| Which native component exists, and what TypeScript source does it replace? | [Native component ledger](../../packages/gateway-rust/native-coverage.json) and live source. Use the [Rust README](../../packages/gateway-rust/README.md) for runtime commands and checkpoint evidence. |
| What behavior has contract evidence? | [Contract coverage](../../tests/contract/coverage.json), [source reviews](../../tests/contract/source-reviews.json), and the [coverage claim gate](../gateway-rust-replacement-board.md#coverage-claim-gate). |
| What is required to change production routing? | [Migration guide](../gateway-rust-migration.md) and [replacement gates](../gateway-rust-replacement-board.md#dependency-waves-and-gates). |
| What does a session or capacity change touch? | [Session ownership and concurrency](../gateway-rust-architecture.md#session-ownership-and-concurrency) and [capacity measurement and gates](../gateway-rust-capacity.md). |

Before choosing a port or reporting progress, reconcile the ledger against current source. For changes to client-visible behavior, trace the caller through the live TypeScript implementation and its native contract evidence.
