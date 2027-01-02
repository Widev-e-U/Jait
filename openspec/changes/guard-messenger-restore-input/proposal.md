## Why

The retired Messenger route forwarded a repeated recovery key to the restore service after the JSON parser chose the final value. That can select a backup the caller did not intend to use. The current Rust handler also reads an already collapsed object. The mapped binary case currently stops at a placeholder key and never demonstrates a successful restore.

## What Changes

Require a single unambiguous recovery key before any restore operation. Keep the existing authentication, request limits, key checks, backup matching and response contract. Supply a complete synthetic backup in the disconnected integration case, retaining the placeholder as a negative control and all original success assertions.

## Impact

Only POST /api/messenger/keys and its offline fixture change. No account data, external Matrix connection, credential store or deployed service is needed. The protected contract records and frozen comparisons stay untouched.
