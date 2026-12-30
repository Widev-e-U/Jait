## ADDED Requirements

### Requirement: Preserve profile ownership during settings migration

The gateway SHALL preserve saved profile ownership and tasks when migrating legacy per-profile skill and tool selections to shared settings.

#### Scenario: Upgrade saved profiles for two owners

- **WHEN** the Rust gateway starts with a schema version 103 database containing profiles with legacy selections
- **THEN** migration 104 stores the normalized settings, preserves existing tasks, ownership and update timestamps, and each authenticated owner sees only their own profile
