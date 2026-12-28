## ADDED Requirements
### Requirement: Saved UTCP approval metadata
The gateway SHALL report a saved approval only for a digest containing exactly 64 lowercase hexadecimal characters.
#### Scenario: Malformed saved approval
- **WHEN** an authenticated owner lists a manual with malformed approval metadata
- **THEN** the manual remains visible with approved false and its file remains unchanged
#### Scenario: Canonical saved digest
- **WHEN** an authenticated owner lists a disconnected manual with a canonical saved digest
- **THEN** the listing reports approved true without granting execution or publishing tools
