## Why

The Linux update inspector follows links while it reads package manifests and checks required files. A staged package can therefore satisfy those checks with files outside the candidate directory.

## What Changes

- Anchor Linux inspection to the staged package directory.
- Require regular files for the package metadata, installed dependency metadata, and required runtime entries.
- Reject invalid candidates before activation is scheduled.
