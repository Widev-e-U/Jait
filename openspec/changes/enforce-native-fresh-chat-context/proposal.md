# Enforce fresh Chat context in the Rust gateway

## Why

Decision 12 lets a user start a fresh Chat without earlier conversations or saved memories in its initial context. The Rust session route currently creates an ordinary session and the native memory and history tools do not check for a fresh start.

## What changes

- Accept an explicit fresh context choice when the owner creates a Chat and persist it with the session.
- Apply the choice while assembling and serving the initial Chat context, including native memory, conversation and cross-chat status lookups initiated by the first turn.
- Save the fresh Chat normally so its own conversation remains available to the owner and to later authorized retrieval.

## Impact

This change covers Rust session creation, first-turn context, and native context tools. Existing Chat creation keeps its default behavior. Decision 12 also defines isolated and temporary conversation modes, which require separate persistence and retrieval controls.
