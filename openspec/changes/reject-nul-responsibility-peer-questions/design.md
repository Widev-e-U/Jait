## Decision

Reject embedded NUL when validating the provider's question text. Keep the existing transactional authority checks. Verify that a mixed batch of valid and invalid questions leaves neither questions nor a new result or checkpoint, and that a valid Unicode question still creates the expected child work.

The TypeScript reference checks the saved SQLite bytes so the comparison does not rely on how a client displays the NUL.
