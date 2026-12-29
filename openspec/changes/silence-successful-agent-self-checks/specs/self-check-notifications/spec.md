## ADDED Requirements

### Requirement: Error-only self-check notifications

The gateway SHALL suppress automatic thread finish notifications for marked agent self-checks unless the thread ends in error.

#### Scenario: Self-check without error
- **WHEN** a self-check finishes with completed or blocked status
- **THEN** the gateway records the status without publishing a finish alert

#### Scenario: Self-check error
- **WHEN** an eligible running self-check ends in error
- **THEN** the owner receives the existing failure alert

#### Scenario: Ordinary thread
- **WHEN** an eligible ordinary thread named Agent self-check completes
- **THEN** the owner still receives its finish alert
