## Why

A completion can include response text even when the provider marks the result as filtered. Returning that text as an answer or retaining it as meeting notes misrepresents an incomplete completion.

## What Changes

Use the existing incomplete-response path for filtered text in both native meeting completion callers. Preserve successful responses from providers that omit the finish reason.
