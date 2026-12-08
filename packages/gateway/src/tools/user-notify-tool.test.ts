import { expect, it, vi } from "vitest";
import { createUserNotifyTool } from "./user-notify-tool.js";

const context = { sessionId: "run", threadId: "run", actionId: "call", projectRoot: "/project", requestedBy: "mcp-client" };

it("uses the authenticated run's owner and identity and returns without waiting", async () => {
  const publish = vi.fn().mockReturnValueOnce(true).mockReturnValueOnce(false);
  const destination = vi.fn().mockReturnValue({ link: "/threads?threadId=run", agent: { id: "j", name: "James" } });
  const tool = createUserNotifyTool({ destination, publish });
  const input = { title: "Briefing ready", message: "Open the run to read it." };
  expect(await tool.execute(input, context)).toMatchObject({ ok: false });
  expect(publish).not.toHaveBeenCalled();
  const owner = { ...context, userId: "owner" };
  const first = await tool.execute(input, owner);
  const retry = await tool.execute(input, owner);
  expect(destination).toHaveBeenCalledWith(owner, "owner");
  expect(publish).toHaveBeenCalledWith("owner", expect.objectContaining({
    synchronized: true, title: "James", body: input.message, agentId: "j", link: "/threads?threadId=run",
  }));
  expect(first).toMatchObject({ ok: true });
  expect(retry).toMatchObject({ ok: true, data: first.data });
});


it("uses the automatic completion ID for an authored result without a title", async () => {
  const publish = vi.fn().mockReturnValue(true);
  const completionId = "thread-complete:run:start";
  const tool = createUserNotifyTool({
    destination: () => ({ link: "/threads?threadId=run", agent: { name: "James", avatar: "Nova" }, completionId }),
    publish,
  });
  const message = "Konkrete Zusammenfassung. ".repeat(22).trim();
  const result = await tool.execute({ message, completion: true }, { ...context, userId: "owner" });
  expect(result).toMatchObject({ ok: true, data: { id: completionId } });
  expect(publish).toHaveBeenCalledWith("owner", expect.objectContaining({
    id: completionId, title: "James", body: message, agentAvatar: "Nova", includeToast: true,
  }));
});
