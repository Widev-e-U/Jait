---
name: jobs
description: "Scheduled actions, recurring jobs, timed reminders and changes to existing schedules."
---

# Jobs

Check the required action in the current tool list first. If it is unavailable, explain which step is blocked and offer the Jobs page. Do not substitute a task or a memory.

1. Check `jait.catalog` and discover scheduler and target tools with `tools.search`. Confirm the intended action, owner, project, time zone, recurrence and delivery destination. Timed notifications require a supported delivery tool and authorization for that delivery. A saved memory reminder or task due date cannot trigger it.
2. Use `cron.list` to find existing jobs, prevent duplicates and verify the target `id`. Only schedule work within the authorized chat and project. If access, approval or delivery support is missing, explain the limitation and provide the relevant catalog link.
3. Use `cron.add` with `name`, a five-field `cron` expression, `toolName` and the target's validated `input`. Check the next occurrence in the user's time zone, including daylight saving changes. Where supported, set `input.__jaitJobMeta.timeZone` to the IANA zone. For a single occurrence also set `input.__jaitJobMeta.once=true`. A date-specific cron expression alone repeats yearly. If the requested timing cannot be represented, leave it unscheduled.
4. For scheduled agent work, use the authorized `thread.control` target with `action=create`, `kind=delivery`, `start=true`, `detach=true`, a bounded `prompt` and the intended `personaAgentId` where applicable. Keep secrets out of job inputs.
5. Use `cron.update` with `id` and requested changes, preserving the complete input when replacing it. Pause with `enabled=false`. Use `cron.remove` only for requested removal. Verify the resulting schedule, enabled state and any approval requirement. Link to the result via `destinationLinks`. Claim successful execution or delivery only with separate evidence.
