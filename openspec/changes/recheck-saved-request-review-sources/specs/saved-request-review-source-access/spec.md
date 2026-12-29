## ADDED Requirements

### Requirement: Check saved source references before returning owner request review

The Rust gateway SHALL check current ownership and retention before returning a checkpoint or tool source reference from a saved native request review. It SHALL preserve the request's historical estimates and mark unavailable originals without disclosing their reference.

#### Scenario: An original remains available

- **GIVEN** a saved request identifies its checkpoint boundary or an exact tool attempt
- **WHEN** the current chat owner requests review and the same-chat original remains available
- **THEN** the gateway shows the saved source reference and estimate

#### Scenario: A transcript edit removes the original

- **WHEN** an earlier request referenced a user message or exact tool attempt that has since been removed
- **THEN** the historical review marks that original unavailable and omits its reference
- **AND** it preserves the request's estimate and selection reason

#### Scenario: A reference is outside the authorized review

- **WHEN** a caller lacks ownership or a recorded reference resolves outside the reviewed chat
- **THEN** the gateway returns no out-of-scope source identifier or content
