## ADDED Requirements

### Requirement: Read and compose privately while disconnected

Clients SHALL encrypt permitted cached content, drafts and pending actions at rest, isolate them by account and project, and distinguish cached data, drafts, queued work and confirmed results. Clients SHALL show when cached data was last synchronized.

#### Scenario: Write on a disconnected phone

- **WHEN** an authorized user reads a cached chat and drafts a reply offline
- **THEN** preserve the draft across restart and queue it only on explicit send

#### Scenario: Protected storage is unavailable

- **WHEN** the device cannot securely persist the content
- **THEN** disable persistent caching and warn before relying on a temporary draft

### Requirement: Reconcile queued work before execution

Clients SHALL support reviewing and cancelling queued actions. On reconnect Jait SHALL refresh permissions and target state, reconcile stable action IDs with execution receipts and revalidate intent before dispatch. It SHALL preserve conflicting edits and ask when a safe merge is ambiguous.

#### Scenario: A delivery acknowledgement was lost

- **WHEN** an action already has a completion receipt
- **THEN** synchronize its result without performing it again

#### Scenario: An update target changed while disconnected

- **WHEN** the installed version now differs materially from the queued plan or execution is uncertain
- **THEN** hold the action for reconciliation and explain what changed before any retry

#### Scenario: Permissions were revoked

- **WHEN** the refreshed policy no longer permits a queued operation
- **THEN** block dispatch and enforce the current access and deletion rules for local copies

#### Scenario: Two devices edited the same passage

- **WHEN** both versions diverge from the last shared revision and cannot merge safely
- **THEN** retain both authorized versions and synchronize the user's resolution

### Requirement: Bound offline execution to device authority

A capable device SHALL execute offline only within locally verifiable, unexpired authority for the specific operation and resources. It SHALL record results locally and synchronize receipts when connected.

#### Scenario: A local check can finish without the gateway

- **WHEN** the device has the required runtime, inputs and valid offline permission
- **THEN** run the check locally and mark its result as local until synchronized

#### Scenario: A live approval is required

- **WHEN** the device lacks capability or cannot verify required approval offline
- **THEN** leave the operation pending with a reason and do not silently reroute it
