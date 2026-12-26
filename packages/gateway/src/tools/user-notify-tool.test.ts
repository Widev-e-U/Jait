import { expect, it, vi } from "vitest";
import { ToolRegistry } from "./registry.js";
import { listAdvertisedMcpTools, listToolsForMcp } from "./mcp-tool-names.js";
import { createUserNotifyTool } from "./user-notify-tool.js";

const context = { sessionId: "run", threadId: "run", actionId: "call", projectRoot: "/project", requestedBy: "mcp-client" };

it("exposes user.notify in the jait_core MCP toolset so external ACP agents can reach the user", () => {
  const registry = new ToolRegistry();
  registry.register(createUserNotifyTool({ destination: vi.fn(), deliverToChat: vi.fn(), publish: vi.fn() }));
  expect(listToolsForMcp(registry, "core").map((tool) => tool.name)).toContain("user.notify");
  expect(listAdvertisedMcpTools(registry, "core").map((tool) => tool.name)).toContain("user.notify");
});

it("tells agents when to stay quiet and how to write for someone who has not followed the work", () => {
  const tool = createUserNotifyTool({ destination: vi.fn(), deliverToChat: vi.fn(), publish: vi.fn() });
  expect(tool.description).toContain("Stay quiet by default");
  expect(tool.description).toContain("the user asked for");
  expect(tool.description).toContain("needs their action");
  expect(tool.description).toContain("Skip routine progress");
  expect(tool.description).toContain("know nothing about your current work");
  const message = tool.parameters.properties.message?.description;
  expect(message).toContain("everyday language");
  expect(message).toContain("what changed for the user");
  expect(message).toContain("linked thread");
});

it("requires an owned saved-agent chat or thread", async () => {
  const publish = vi.fn();
  const deliverToChat = vi.fn();
  const destination = vi.fn().mockReturnValue(null);
  const tool = createUserNotifyTool({ destination, deliverToChat, publish });
  const input = { message: "Open the run to read it." };
  expect(await tool.execute(input, context)).toMatchObject({ ok: false });
  const ordinaryChat = { ...context, userId: "owner" };
  expect(await tool.execute(input, ordinaryChat)).toMatchObject({ ok: false });
  expect(destination).toHaveBeenCalledExactlyOnceWith(ordinaryChat, "owner");
  expect(deliverToChat).not.toHaveBeenCalled();
  expect(publish).not.toHaveBeenCalled();
});

it("posts saved-agent updates and notifies the owner with a direct chat link", async () => {
  const publish = vi.fn().mockReturnValue(true);
  const deliverToChat = vi.fn().mockReturnValue({ sessionId: "agent-chat", content: "Done" });
  const tool = createUserNotifyTool({
    destination: () => ({
      link: "/threads?threadId=run", threadId: "run",
      agent: { id: "j", name: "James", avatar: "Nova" },
    }),
    deliverToChat, publish,
  });
  for (const input of [{ message: "Progress update" }, { message: "Final result", completion: true }]) {
    const result = await tool.execute(input, { ...context, userId: "owner" });
    expect(result).toMatchObject({ ok: true, data: { destinationLinks: [{ href: "/chat?sessionId=agent-chat", label: "Open the agent's chat" }] } });
  }
  expect(deliverToChat).toHaveBeenCalledTimes(2);
  expect(deliverToChat.mock.calls[0]).toMatchObject(["owner", "j", expect.stringMatching(/^user-notification:/), "Progress update", "run"]);
  expect(publish).toHaveBeenCalledTimes(2);
  expect(publish).toHaveBeenCalledWith("owner", expect.objectContaining({
    synchronized: true, title: "James", body: "Done", agentId: "j", link: "/chat?sessionId=agent-chat",
  }));
});

it("lets the usual reply handle notification from within the direct chat", async () => {
  const publish = vi.fn().mockReturnValue(true);
  const deliverToChat = vi.fn();
  const tool = createUserNotifyTool({
    destination: () => ({
      link: "/chat?sessionId=agent-chat", agent: { id: "j", name: "James" }, inAgentChat: true,
    }),
    deliverToChat, publish,
  });
  const result = await tool.execute({ message: "See my reply above" }, { ...context, userId: "owner" });
  expect(result).toMatchObject({ ok: true, data: { destinationLinks: [{ href: "/chat?sessionId=agent-chat" }] } });
  expect(deliverToChat).not.toHaveBeenCalled();
  expect(publish).not.toHaveBeenCalled();
});

it("uses the automatic completion ID for an authored result without a title", async () => {
  const publish = vi.fn().mockReturnValue(true);
  const completionId = "thread-complete:run:start";
  const tool = createUserNotifyTool({
    destination: () => ({
      link: "/threads?threadId=run", agent: { id: "j", name: "James", avatar: "Nova" }, completionId,
    }),
    deliverToChat: (_userId, _agentId, _id, content) => ({ sessionId: "agent-chat", content }),
    publish,
  });
  const message = "Konkrete Zusammenfassung. ".repeat(22).trim();
  const result = await tool.execute({ message, completion: true }, { ...context, userId: "owner" });
  expect(result).toMatchObject({ ok: true, data: { id: completionId } });
  expect(publish).toHaveBeenCalledWith("owner", expect.objectContaining({
    id: completionId, title: "James", body: message, agentAvatar: "Nova", includeToast: true,
  }));
});

it("queues no notification when the direct message could not be saved", async () => {
  const publish = vi.fn();
  const tool = createUserNotifyTool({
    destination: () => ({ link: "/threads?threadId=run", agent: { id: "j", name: "James" } }),
    deliverToChat: () => undefined,
    publish,
  });
  expect(await tool.execute({ message: "Update" }, { ...context, userId: "owner" })).toMatchObject({ ok: false });
  expect(publish).not.toHaveBeenCalled();
});

it("rejects blank notifications before delivery", async () => {
  const publish = vi.fn();
  const tool = createUserNotifyTool({ destination: vi.fn(), deliverToChat: vi.fn(), publish });
  expect(await tool.execute({ message: " " }, { ...context, userId: "owner" })).toMatchObject({ ok: false, message: expect.stringContaining("800") });
  expect(publish).not.toHaveBeenCalled();
});

it("requires a title for unnamed agents and rejects non-text messages before delivery", async () => {
  const publish = vi.fn();
  const tool = createUserNotifyTool({ destination: () => ({ link: "/threads", agent: { id: "j", name: "" } }),
    deliverToChat: vi.fn(), publish });
  const owner = { ...context, userId: "owner" };
  expect(await tool.execute({ message: "Ready" }, owner)).toMatchObject({ ok: false, message: expect.stringContaining("title") });
  expect(await tool.execute({ message: null as unknown as string, title: "Ready" }, owner)).toMatchObject({ ok: false });
  expect(publish).not.toHaveBeenCalled();
});
