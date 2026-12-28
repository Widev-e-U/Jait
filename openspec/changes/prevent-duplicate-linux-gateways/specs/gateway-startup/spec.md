## ADDED Requirements

### Requirement: Exclusive Linux server
The Rust gateway SHALL reserve one server slot per Linux user and network namespace across ports and database paths.

#### Scenario: Another server owns the slot
- **WHEN** a CLI or desktop server attempts to start while another owns the slot
- **THEN** startup fails without signalling the existing server

#### Scenario: Server exits
- **WHEN** the server exits
- **THEN** a subsequent server can acquire the slot without manual cleanup
