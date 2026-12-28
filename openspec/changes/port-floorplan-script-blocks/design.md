## Context

The shared Floorplan page safety module distinguishes script elements from text in comments, titles, styles and text areas. The native exporter currently searches for the next script-shaped substring.

## Decisions

Use the existing HTML tokenizer with its script and raw text modes. Hash script text incrementally in document order, deduplicate identical hashes and omit elements with a source attribute. The tokenizer applies the browser's line-ending normalization. Preserve the existing policy directives and placement.

The shared skill continues to handle page generation, local policy and editor links. This change covers script discovery in the native export policy.
