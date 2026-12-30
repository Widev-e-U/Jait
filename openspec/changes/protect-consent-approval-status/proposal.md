## Why
A cached session approval flag can expose an owner's decision or show stale permission after revocation.

## What Changes
Prevent storage of successful session approval status reads.

## Impact
Keep authentication, session ownership, errors, payloads and approval mutations unchanged.
