## Why

The matrix review audit allocates the full contents of each source file when it checks a recorded fingerprint. A large input can increase memory use during the audit and the offline binary closeout.

## What Changes

Calculate reviewed source fingerprints in fixed-size chunks through the existing guarded file descriptor. Preserve the audit report, missing-file handling, and matrix credit rules.
