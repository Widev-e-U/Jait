## Context

Title generation runs separately from chat submission. A suggestion skips that request and a file alone can supply an empty prompt. A model can also return the placeholder.

## Goals / Non-Goals

Preserve the selected provider for new prompts and avoid provider calls during history recovery. Keep existing session storage and manual rename behavior.

## Decisions

Use visible prompt text or an upload label for new chats. After a complete, idle history loads, offer a bounded first user label through a conditional session update. Recheck ownership, active state and placeholder eligibility on the server. Deduplicate in-flight work. Animate only automatic transitions in the row, leaving stored names and accessible text complete.

## Risks / Trade-offs

A local label may be less descriptive. Skip incomplete histories and protected chats. The reveal simulates streaming after a completed title arrives.
