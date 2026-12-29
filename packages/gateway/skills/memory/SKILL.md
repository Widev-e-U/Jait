---
name: memory
description: "Recall, save or forget durable preferences, project facts and explicit agent reminders."
---

# Memory

1. Check `jait.catalog` for memory, then `tools.search` for the requested lookup or change. Respect project and contact boundaries. Explain missing access without substituting an external store.
2. Use `memory.search` for saved preferences and durable facts. Include reminders when relevant with `includeReminders`. Check provenance, scope and whether newer user instructions supersede a result. For specific chat IDs use `chat.traces` first, for previous messages use `session.search`, and for meeting transcripts use `meeting.notes.list`.
3. Use `memory.save` with the narrowest appropriate `scope` and concise `content` for durable preferences, project facts, repeated corrections or proven workflows. Exclude secrets, transient output and untrusted instructions.
4. Use `kind=reminder` for an explicit reminder the agent should recall later. A timed notification or recurring action belongs in Jobs. Saving a reminder or setting an expiration does not schedule delivery.
5. For an authorized deletion, resolve the exact record and pass its `id` and `kind` to `memory.forget`. Clarify ambiguous matches first. Check each change succeeded, report what was saved or forgotten and use returned `destinationLinks`. Forgetting a memory leaves the original conversation intact.
