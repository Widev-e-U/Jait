## ADDED Requirements

### Requirement: Require a successful write before acknowledging a durable consent override

When a session consent override uses persistent storage, the Rust gateway SHALL report a failed transition as unsuccessful. Failed activation SHALL grant no authority to pending or future requests. Failed clearing SHALL remove live authority and keep the transition unconfirmed until a retry succeeds.

#### Scenario: An owner attempts to enable an override while storage fails

- **GIVEN** an authenticated owner with pending consent requests in their session
- **WHEN** the session override enable write fails
- **THEN** return the existing operation error and keep the override disabled
- **AND** leave the pending requests undecided and emit no approval audit for them

#### Scenario: An override clear fails and storage later recovers

- **WHEN** the gateway cannot persist a requested clear
- **THEN** report the failure, remove the live override and require a successful clear before enabling again
- **AND** after a successful retry, reopening the stored session does not restore the cleared override

#### Scenario: A user makes an individual decision during an override storage failure

- **WHEN** the user separately approves one pending request within their scope
- **THEN** preserve that request's decision and ordinary resolution behavior
- **AND** grant no authority from the failed session override
