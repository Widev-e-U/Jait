## ADDED Requirements

### Requirement: Maintenance history can seek by job ID

The Rust gateway SHALL use a direct job predicate when listing maintenance runs for a nonempty job ID.

#### Scenario: An authenticated caller lists runs for one job

- **WHEN** a caller supplies a nonempty job ID and a limit
- **THEN** the gateway queries that job through a bound equality predicate eligible for the existing job index
- **AND** returns at most the requested limit in timestamp-descending order with the existing ID tie-break

#### Scenario: The caller omits the job filter

- **WHEN** the job ID is absent or empty
- **THEN** the gateway lists recent runs across jobs with the same ordering and limit rules
