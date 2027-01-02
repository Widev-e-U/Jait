## Why

The Usage modal can keep old limits and show refresh errors for Claude Code, Mistral Vibe, Muse Code and Ollama. Some checks use a different installation from the signed-in profile. Other checks stop on an incomplete response or retain an obsolete quota window.

## What Changes

- Read subscriptions through the saved profile's isolated provider tools and handle recoverable responses within a bounded check.
- Use the available Ollama usage connection and keep reported reset times.
- Replace superseded limits after a successful refresh. Retain the newest saved data and surface genuine errors on failure.

## Capabilities

### New Capabilities

- `provider-usage-recovery` covers the affected providers and the Usage modal's recovery behavior.

## Impact

Rust gateway provider checks, stored usage observations and web usage refresh behavior. The summary API stays compatible. No schema migration or new credentials are required.
