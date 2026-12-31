## Context

The adapter checks raw and translated JSON separately.

## Goals / Non-Goals

Isolate the second check. Keep production defaults and network policy unchanged.

## Decisions

Use the same short UTF-8 input twice. Count calls and capture the translated byte length in a mock transport. Compare with the retired adapter offline.

## Risks / Trade-offs

Serialization changes may shift the boundary. Verify the raw length and exact transmitted size in the fixture.
