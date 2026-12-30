## ADDED Requirements

### Requirement: Check stored browser approvals before replay

Both Rust HTTP streams SHALL stop before an approval_required row with a missing, blank or non-string request_id, call_id or tool, or missing args.

#### Scenario: An owner resumes both streams

- **WHEN** a valid browser approval with null arguments precedes an incomplete approval and a token
- **THEN** each stream preserves the first call ID and cursor and returns replay_required without exposing either later row

#### Scenario: Another account requests the stream

- **WHEN** another account requests either stream
- **THEN** the gateway denies access without exposing the approval
