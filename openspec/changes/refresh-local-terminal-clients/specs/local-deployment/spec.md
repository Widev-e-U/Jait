## ADDED Requirements

### Requirement: Build the local terminal and node clients from frozen sources
A full local Rust deployment SHALL build terminal chat and the outbound node client from its frozen snapshot using the existing Node toolchain. The verified runtime fingerprint SHALL cover the new files.

#### Scenario: The previous release has old clients
- **WHEN** a full deployment inherits old client files even though the web application can be reused
- **THEN** the package exposes the current terminal settings and node folder controls
- **AND** the previous installation remains unchanged

#### Scenario: The client build fails
- **WHEN** a required source, build tool or client entry point is missing or incompatible
- **THEN** preparation fails before activation and the running service remains unchanged

#### Scenario: The user stages just the Rust backend
- **WHEN** deployment uses the backend-only staging option
- **THEN** the installed web and terminal clients remain in place and the deployment skips the client build
