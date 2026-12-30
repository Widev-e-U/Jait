## Existing delivery

The Rust and archived gateways persist automatic goal follow-ups with a key derived from the active goal revision and ordered milestone status and owner values. The saved prompt lists the open milestones whose non-coordinator owners are current, unpaused members. Claim and admission already check the authenticated owner, room, recipient, project and inherited authority. The goal check currently compares only the active revision.

## Approach

Share the existing key and milestone selection with the pre-start check. For a gateway-generated goal follow-up, require the stored key to match the current milestone progress. Also require the saved prompt to contain the same generated list for current eligible members. Apply the check at claim and when preparing or admitting the turn so a queued request cannot prompt work based on changed progress or a paused worker. Preserve the existing failure handling and let other eligible room deliveries proceed.

The stored key and message format already exist on both gateways. Use them for rows written before this change. Ordinary room messages and historical review records continue through their existing checks. This change uses no inference from the wording of user assignments and establishes no new task dependencies.

## Verification

Extend the migrated gateway fixture to cover a changed owner, an accepted milestone, a paused owner, a changed milestone after claim and an eligible current follow-up. Include another queued assignment after a stale follow-up. Inspect the claim and initial admission call sites.

This change covers part of [Decision 41](../define-rust-gateway-product/decisions.md#41-synchronize-direct-intervention-across-delegated-work).
