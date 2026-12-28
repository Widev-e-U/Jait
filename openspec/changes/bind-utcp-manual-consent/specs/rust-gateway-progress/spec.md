## ADDED Requirements

### Requirement: Owner-bound one-time UTCP consent
The Rust gateway SHALL stage a proposed plain GET manual only for an authenticated installation owner in an active local chat with an individual approval for that exact proposal.

#### Scenario: An owner explicitly approves a single proposal
- **WHEN** the original owner approves that request once and the chat authority and stored target remain valid
- **THEN** staging returns the proposed row without saving, discovering or approving any tools

#### Scenario: A different principal or scope tries to decide
- **WHEN** another principal, a session-wide approval, a permanent approval or an unbound decision tries to approve the request
- **THEN** no candidate is returned

#### Scenario: A request expires or has already settled
- **WHEN** an expired or previously settled request receives an approval
- **THEN** the approval cannot authorize staging another proposal

#### Scenario: Authority changes
- **WHEN** the chat becomes unavailable or the stored target changes after the prompt
- **THEN** staging fails before returning a candidate
