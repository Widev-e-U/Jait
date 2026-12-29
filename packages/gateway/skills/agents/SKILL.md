---
name: agents
description: "Saved agent profiles, team membership, reporting lines, team chat and addressed handoffs."
---

# Agents

1. Check `jait.catalog` and discover allowed operations with `tools.search`. Use `agent.profiles.inspect` or `agent.profiles` with `action=list` or `get` and the saved profile `id`. Resolve the person, team and manager before editing. Explain missing access and offer a supported setup link.
2. Before creating a profile, explain that saved agents can work independently and run scheduled tasks. Jait asks for individual approval for recognized outgoing actions such as email. Scripts and provider tools may access the network directly.
3. Use `agent.profiles` with `action=create` and a `profile` containing `name` and `providerId`. For `update`, pass the verified `id` and only requested profile fields. `reportsToId` sets the manager and `null` clears it. Preserve repository, skill and tool restrictions. Verify authorization before deletion or expanding access.
4. Use `team.chat` with `list` or `get` for authorized room history. Keep direct replies in the original chat. For an authorized private relay use `agentId` alone. Address team handoffs with `recipientIds`, a clear goal and the expected result. To question an existing worker, include its `targetSessionId` and owner. Keep the same `clientKey` on retries.
5. For coordinated work, set the goal and criteria before assigning work. Track milestones with evidence and verify results before completion. Assignments, questions and reviews can launch work. Avoid duplicate dispatch. Use `recipientIds=[]` for passive room updates.
6. Verify the saved profile or delivered message and use returned `destinationLinks`. Saving task preferences does not schedule or launch work. Use the jobs workflow for scheduling and threads for direct worker execution.
