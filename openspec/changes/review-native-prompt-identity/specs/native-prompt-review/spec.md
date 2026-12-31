## ADDED Requirements

### Requirement: Preserve evidence across a prompt identity review
The native ledger SHALL keep the previous prompt registry fingerprint and receipt when recording a new identity review.

#### Scenario: An identity-only change matches the serial contract
- **WHEN** the embedded identity agrees with the live default and the reviewed inputs match the passing serial receipt
- **THEN** the registry record SHALL retain its prior evidence and identify the new reference and receipt

#### Scenario: Inputs drift
- **WHEN** a reviewed input no longer matches or the delta includes another change
- **THEN** the identity review SHALL leave the ledger unchanged
