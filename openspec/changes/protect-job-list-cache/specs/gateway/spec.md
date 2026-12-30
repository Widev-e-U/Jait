## ADDED Requirements
### Requirement: Private job lists
The Rust gateway SHALL send Cache-Control with private, no-store on every successful GET /api/jobs page and preserve filtering and ownership.

#### Scenario: An owner lists jobs
- **WHEN** an owner lists a disabled job with default settings
- **THEN** the response includes that job and private, no-store

#### Scenario: The page is empty
- **WHEN** a disabled job is filtered out or belongs to another account with no shared jobs
- **THEN** the empty page retains private, no-store and a zero total
