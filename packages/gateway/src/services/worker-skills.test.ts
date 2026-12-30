import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { SkillRegistry } from "../skills/index.js";
import { loadWorkerSkills } from "./worker-skills.js";

const thread = { userId: "owner", personaAgentId: null, skillIds: null };
const threads = { getPersonaAgent: () => null };
const bundled = fileURLToPath(new URL("../../skills", import.meta.url));

describe("worker skill scope", () => {
  it("delivers the matching workflow and its tool guidance for every short command", async () => {
    const registry = new SkillRegistry();
    await registry.discover([{ path: bundled, source: "bundled" }]);
    const operations = {
      email: "email_conversation_draft", calendar: "calendar_events", browser: "browser.handoff",
      agents: "agent.profiles", memory: "memory.forget", messenger: "messenger.rooms",
      threads: "thread.control", meetings: "meeting.notes.read", tasks: "jait.todos",
      jobs: "cron.add", history: "chat.traces", homeassistant: "homeassistant.states", settings: "settings.get",
    };
    for (const [id, operation] of Object.entries(operations)) {
      const result = await loadWorkerSkills(registry, thread, threads, "/" + id);
      expect(result.loaded.map(skill => skill.id)).toEqual([id]);
      expect(result.block).toContain(operation);
      expect(result.block).toContain("jait.catalog");
      expect(result.block).toContain("tools.search");
    }
  });

  it("uses enabled pins independent of legacy profile selections and respects empty lists", async () => {
    const registry = new SkillRegistry();
    await registry.discover([{ path: bundled, source: "bundled" }]);
    const pinned = { ...thread, personaAgentId: "agent", skillIds: ["email", "calendar", "debugging"] };
    const scoped = { getPersonaAgent: (id: string, owner: string) => {
      expect([id, owner]).toEqual(["agent", "owner"]);
      return { usesAllSkills: false, skillIds: ["calendar", "debugging"] };
    } };
    const result = await loadWorkerSkills(registry, pinned, scoped, "continue");
    expect(result.loaded.map(s => s.id)).toEqual(["calendar", "email"]);
    expect(result.discoverable.map(s => s.id)).toEqual(["debugging"]);
    expect(result.block).toContain("calendar_events");
    expect(result.block).toContain("email_accounts");
    expect(result.block).toContain("<skillDiscovery>");
    expect((await loadWorkerSkills(registry, pinned, threads, "/calendar")).block).toBeNull();
    expect((await loadWorkerSkills(registry, { ...thread, skillIds: [] }, threads, "/calendar")).block).toBeNull();
    registry.setEnabled("calendar", false);
    registry.setEnabled("email", false);
    expect((await loadWorkerSkills(registry, pinned, scoped, "/calendar")).loaded).toHaveLength(0);
  });

  it("does not read an impostor or silently substitute a native client", async () => {
    const registry = new SkillRegistry();
    await registry.discover([{ path: bundled, source: "bundled" }]);
    const email = registry.get("email")!;
    expect((await loadWorkerSkills(registry, thread, threads, "/himalaya read my inbox")).loaded).toHaveLength(0);
    for (const source of ["plugin", "bundled"] as const) {
      const other = new SkillRegistry();
      other.add({ ...email, source });
      expect((await loadWorkerSkills(other, thread, threads, "/email")).block).toBeNull();
    }
  });
});
