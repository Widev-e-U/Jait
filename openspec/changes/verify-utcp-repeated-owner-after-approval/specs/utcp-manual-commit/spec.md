## ADDED Requirements

### Requirement: Reject repeated owner keys after approval

The staged replacement validator SHALL reject repeated decoded owner keys under the commit lock even when the last value matches the approved owner.

#### Scenario: An escaped key hides a conflicting owner
- **WHEN** a conflicting owner precedes an escaped copy of the approved owner field while the approved replacement waits for the document lock
- **THEN** the validator rejects the replacement after admission, leaves every saved byte unchanged and releases the lock

#### Scenario: A single owner remains unchanged
- **WHEN** the approved target still contains the original single owner and all other fields are unchanged
- **THEN** validation retains the guard for the candidate without writing the manual
