## ADDED Requirements

### Requirement: Exercise synthetic checkout through the native preview proxy
The Rust test suite SHALL exercise the synthetic checkout's HTTP redirects
and shipping validation through a preview registered to an authenticated owner.

#### Scenario: An owner opens the checkout
- **WHEN** the owner requests checkout through its registered preview port
- **THEN** the gateway rewrites each relative redirect to the preview prefix
- **AND** anonymous callers and another authenticated account cannot reach the fixture

#### Scenario: The shipping form receives valid input
- **WHEN** the owner submits a nonblank name and accepted terms
- **THEN** the proxy forwards the form and returns the 303 payment redirect

#### Scenario: The shipping form receives invalid input
- **WHEN** the name is blank or terms are absent
- **THEN** the fixture returns the shipping form with a 422 response and no redirect
