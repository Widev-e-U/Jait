## ADDED Requirements

### Requirement: Private GitHub App connection lists

The Rust gateway SHALL send Cache-Control: no-store on successful authenticated GET /api/github-apps responses without changing the owner filter or response body.

#### Scenario: An owner lists connections before and after registration

- **WHEN** an authenticated owner requests an empty list and later a populated list
- **THEN** both responses carry no-store and retain the correct connections and configured count
