## Context

The Markdown renderer already opens absolute file paths in the project viewer. The same viewer resolves relative paths when they come from inline code. A Markdown link such as `[Rueckmeldungen.md](Rueckmeldungen.md)` currently misses that path.

## Goals / Non-Goals

- Open relative Markdown file links through the existing project file callback.
- Keep handling for ordinary links, downloads, and project access checks in their existing layers.

## Decisions

- Recognize relative file destinations in the shared path parser. Decode escaped path characters and retain supported line and column references.
- Use the existing project file link and viewer in chat. The Markdown document viewer supplies its own callback to resolve links relative to the document.

## Risks / Trade-offs

- A relative URL can resemble a filename. Recognize file-shaped destinations and preserve the current routing priority for web URLs, Jait pages, and explicit downloads.
