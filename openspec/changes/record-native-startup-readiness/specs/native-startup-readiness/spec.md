## ADDED Requirements

### Requirement: Record verified native startup readiness

The source ledger SHALL link both network-isolated reference checks and the native first-use contract before crediting a partial mapping for the Node Web Crypto startup shim.

#### Scenario: Native token helpers work on first use

- **WHEN** the focused contract uses the production token helpers on ordinary threads before gateway startup
- **THEN** the helpers successfully sign and verify fixture tokens and enforce their existing key, expiration, and resource checks

#### Scenario: Reference shim preserves or installs Web Crypto

- **WHEN** the reference shim is imported in fresh isolated processes with and without the global Web Crypto object
- **THEN** it preserves the existing object's identity or installs Node Web Crypto, respectively
