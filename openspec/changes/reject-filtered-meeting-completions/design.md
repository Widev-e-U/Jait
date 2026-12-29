## Decision

Centralize text validation after the bounded JSON read. Handle a first-choice finish reason of `content_filter` using the existing handling for `length`. Keep the request, provider configuration, error responses, and durable meeting retry behavior unchanged.
