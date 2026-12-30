## Why
The thread fixture clears the gateway environment. Text-only question forks then try to create private workspaces on the offline container's read-only filesystem.

## What Changes
Give the child gateway the existing disposable root for temporary directories. Preserve all test assertions, isolation settings and production code.
