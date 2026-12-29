## ADDED Requirements

### Requirement: Match the shutdown checkpoint to the imported turn

The offline history importer SHALL require a matching turn identifier when a shutdown checkpoint is the latest terminal event for an interrupted request.

#### Scenario: An offline import encounters matching and stale shutdown checkpoints

- **WHEN** the binary imports a synthetic database with matching and stale shutdown checkpoints and the import is repeated
- **THEN** the matching request is queued once with its previous recovery attempt count
- **AND** the stale checkpoint creates no recovery record and leaves the original marker available for inspection

#### Scenario: The inventory presents private shutdown evidence

- **WHEN** the matrix records the recovery comparison
- **THEN** the shutdown checkpoint remains excluded from the public interface coverage count
