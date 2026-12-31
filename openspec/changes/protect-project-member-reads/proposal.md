## Why

Project member lists identify users and reveal management rights. The isolated TypeScript callback omitted cache controls on ten requests, including access denials. Rust currently handles HEAD through the owner-only branch.

## What Changes

Send private, no-store on GET and HEAD member lists and denials. Check HEAD against the same membership rules as GET.

## Impact

Preserve owner-only membership changes, list fields, revocation and archived project behavior. Limit comparative credit to cache protection.
