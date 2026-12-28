## Why

A chat reply can refer to a file by its project-relative path. Jait currently hands some of those links to the browser, which cannot open the project document.

## What Changes

- Route relative Markdown file links through the existing project file viewer.
- Apply the same handling to saved messages when they are reopened.

## Capabilities

### New Capabilities

- `chat-file-links` covers how the Markdown renderer opens relative project files.

### Modified Capabilities

None.

## Impact

The web Markdown renderer, project path parsing, and message link verification are affected.
