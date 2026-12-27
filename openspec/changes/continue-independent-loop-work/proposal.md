## Why

A loop can park on a single result even when other parts of its goal are actionable. In one observed rerun the Rust build queue alone took 638 seconds. A shorter initial terminal wait cannot recover that time once a checkpoint requests a wait.

## What Changes

- Ask the agent to identify independent work before launching a long command and act on it after the command yields.
- Make the reason for a genuine wait visible through the existing checkpoint summary.
- Preserve explicit waits, execution ownership, approvals, turn budgets and build serialization.

## Impact

Both gateways generate loop instructions. No database migration, new tool fields, client changes or changes to existing saved waits are required.
