## Why

When the gateway reopens a conversation, it can replace an older tool result with a reference to its saved message and call. The reference currently opens a recent slice of chat history. Once the source message falls outside that slice, the user or agent cannot follow the reference to the original attempt.

## What Changes

- Let the existing conversation trace tool resolve an exact saved message and tool call within an authorized chat.
- Put the two identifiers in the recovery reference's callable arguments.
- Report when the requested attempt is unavailable through the same bounded trace path.

## Impact

This implements a gateway part of decision 40 and [collaboration visibility](../define-rust-gateway-product/specs/collaboration-visibility/spec.md). It affects the exact recovery of retained chat tool attempts. The same tool can still return recent chat and Thread history.
