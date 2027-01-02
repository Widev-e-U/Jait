## Why

With repeated keys in stored session metadata, parsing into a JSON object can silently hide an earlier remote node. The exact execution location matters when the gateway asks an owner to approve a local manual.

## What Changes

Require unambiguous stored metadata for the internal UTCP manual stage, both when requesting individual consent and when validating the approved candidate after obtaining the document lock. Cover escaped key spellings and updates during the wait.

## Impact

Only the internal Rust manual stage changes. Ordinary session reads, chat selection and unrelated tools keep their contracts. The public writer remains unavailable. No discovery, file write or network capability is added.
