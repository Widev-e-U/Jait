## Design

During inbox projection, compare the evidence for each eligible message against the earlier projection for the same identifier. Collapse identical projections. On a conflict, return the existing unavailable result. The refresh path preserves the persisted cursor, records the existing unavailable status, and clears cached evidence.
