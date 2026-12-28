import { expect, it } from "vitest";
import { createJaitCatalogTool } from "./catalog-tools.js";
import { cameraTools } from "./camera.js";
import { ToolRegistry } from "./registry.js";

it("registers local camera operations and scopes stop to an active capture", async () => {
  const registry = new ToolRegistry();
  for (const tool of cameraTools()) registry.register(tool);
  const chat = { userId: "fixture", sessionId: "fixture", actionId: "fixture", requestedBy: "test", projectRoot: "." };
  for (const op of ["inspect", "plan", "install", "live", "snapshot", "stop"]) {
    expect(registry.get("camera." + op)).toBeDefined();
  }
  const catalog = await createJaitCatalogTool(registry).execute({ query: "camera" }, chat);
  expect(catalog.data).toMatchObject({
    matches: expect.arrayContaining([expect.objectContaining({ name: "camera.inspect" })]),
  });
  const stop = registry.get("camera.stop")!;
  const pending = registry.get("camera.live")!.execute({ device: "invalid" }, chat);
  expect((await stop.execute({}, { ...chat, sessionId: "other" })).message).toContain("No active");
  expect((await stop.execute({}, chat)).message).toContain("cancellation");
  expect((await pending).ok).toBe(false);
  expect((await stop.execute({}, chat)).message).toContain("No active");
});
