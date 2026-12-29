## Why

The shared dependency scanner omits npm shrinkwrap files from its offline report.
The native gateway needs a local inventory path that reads the authoritative lock
without registry requests or project writes.

## What Changes

- Add an explicit Linux CLI mode for inventorying one npm package with a sibling
  shrinkwrap or package lock.
- Keep the existing dependency-review skill as the project-wide, multi-ecosystem
  workflow.
