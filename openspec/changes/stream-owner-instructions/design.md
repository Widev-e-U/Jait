## Context

The gateway selects the owner file before composing a prompt. The TypeScript reference reads it as UTF-8, trims both ends and slices in UTF-16 units. Reading only the first bytes would lose leading whitespace handling and invent truncation for trailing spaces.

## Decisions

Decode fixed size blocks, retaining any incomplete UTF-8 sequence between reads. Keep at most the first 12,000 UTF-16 units after leading whitespace and remember the end of significant text. A non-whitespace character extending past that limit confirms truncation. Preserve a split surrogate at the boundary. Read to the end even after overflow so a late I/O error discards the result. Memory stays bounded while read time remains proportional to file size.

## Verification

Compare synthetic files against the offline TypeScript loader. Exercise short reads, malformed and incomplete sequences, whitespace runs, the exact limit, surrogate splits, and late errors. Recheck embedded assets and preserve the separate contract and authenticated binary gates. Do not infer matrix credit from a library test.
