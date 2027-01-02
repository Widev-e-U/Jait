---
name: tasks
description: "Saved Todo page tasks, repository follow-ups, due dates, priorities and completion status."
---

# Tasks

If `jait.todos` is unavailable, explain that this chat cannot change saved tasks and offer the Todo page. Never claim that a temporary plan updated the board.

1. Check `jait.catalog` and `tools.search` for `jait.todos`. Use `todo` only for the current chat's temporary plan, passing the complete `todoList` each time. Use jobs for timed actions and calendar for appointments. A due date alone sends no notification.
2. For saved work, use `jait.todos` with `action=list` to resolve the repository and existing items. Default to the active project. Only supply a verified `repoId` within the authorized scope. If persistence is unavailable, explain this and offer the catalog's Todo page link.
3. Use `action=add` with a clear `message` describing the future task. Include requested fields such as `dueDate` in `YYYY-MM-DD` form, `priority` (`low`, `normal`, `high`) and lowercase `tags`. Resolve relative dates in the user's time zone.
4. Use `action=update` with the exact `todoId` and changed fields only. Valid saved statuses are `open`, `in_progress` and `done`. An empty `dueDate` clears it. Use `remove` only for an authorized deletion. Verify the saved change or removal before claiming success. Use returned `destinationLinks` for saved items and omit page links for internal plans.
