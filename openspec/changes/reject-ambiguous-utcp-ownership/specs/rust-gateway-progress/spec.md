## ADDED Requirements
### Requirement: Unambiguous saved UTCP ownership
The gateway SHALL reject repeated object keys in a saved UTCP document before using its owner or approval.
#### Scenario: An escaped key repeats a manual owner
- **WHEN** a saved manual has two ownerId keys after JSON decoding
- **THEN** startup reports only an invalid configuration event, does not contact the manual, and leaves the file unchanged
#### Scenario: Different manuals use the same field names
- **WHEN** multiple valid saved manuals have unique fields within each object
- **THEN** the gateway preserves normal owner-scoped discovery
