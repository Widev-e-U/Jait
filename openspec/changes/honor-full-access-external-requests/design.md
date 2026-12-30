# Design

The model decides whether to propose an external call. Give native and provider chats the same guidance before tool use. Evaluate who receives what, why the user would expect it and what could change. If unsure, ask a short question in chat and wait. Use `user.ask` where available. Keep the request out of the same batch as the question. If the user declines or cannot answer, leave it unsent. A routine, clearly appropriate public lookup can proceed directly.

Keep this judgment in the model instructions. The gateway enforces authority separately and does not infer a grant from a chat answer. Describe both modes so a reused provider session does not rely on a stale mode. Only a live chat grant can carry Full Access through the Model Context Protocol (MCP). Preserve caller identity, scoped execution, supervised handoffs, device permissions and independent safeguards for consequential actions.

For web requests and enabled external MCP calls, omit the Full Access approval strip and retain Supervised review. Verify the destination, credentials and current authority at dispatch. Never enable approve-all or create a standing permission.

Check the instructions actually assembled for native and provider chats. Exercise the consent executor with local effects for both modes, rejection and scope boundaries. Test request binding without sending a real search.
