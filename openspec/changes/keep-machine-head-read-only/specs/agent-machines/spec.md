## ADDED Requirements

### Requirement: Machine listing cannot enroll or edit machines

The gateway SHALL authenticate GET and HEAD requests for the machine list and limit both methods to reading the caller's overview. The gateway SHALL accept enrollment and action inputs only through POST.

#### Scenario: An owner requests headers

- **WHEN** a signed-in owner sends HEAD to the machine list with no body or with valid enrollment data
- **THEN** the gateway returns the listing status and private, no-store policy with an empty body
- **AND** the request neither creates an enrollment nor changes the name or version of an existing one

#### Scenario: A caller has no session

- **WHEN** a caller sends HEAD to the machine list without signing in
- **THEN** the gateway returns the authentication denial with an empty body
- **AND** it makes no change to the inventory

#### Scenario: A caller requests an action with HEAD

- **WHEN** an owner sends a valid removal body to the machine action path using HEAD
- **THEN** the gateway rejects the method and leaves the enrollment unchanged
- **AND** the same owner can still remove the entry by POST with the current version
