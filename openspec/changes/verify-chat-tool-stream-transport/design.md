## Context

The web chat hook forwards live tool events to the guide. The reference chat route writes server-sent events (SSE) and the Rust chat binary exposes those frames on the same HTTP stream.

## Decisions

Record stream evidence separately from socket evidence. Accept only the observed client-only sites and direction with a Rust reference. Use the existing enabled-test validator. Show how each event is delivered in the inventory and the comparison details. A changed sender, missing test or ambiguous mapping fails generation. No socket broadcast or comparative advantage follows from this mapping.

## Local activity actions

The session activity hook now sends a resource subscription. Its reducer compares the typed update parameter with five local action names. Recognize those comparisons only inside the reviewed reducer in that hook. Keep every other message, including identical names on another receiver, and keep the real subscription and streaming snapshot evidence.

## Verification

Trace the reference and client offline. Exercise both decisions on the native consent path and the provider adapter through the isolated binary runner. Compare candidate keys, exclusions and the original review records before and after generation.
