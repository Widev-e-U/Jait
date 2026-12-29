import { formatSkillsForPrompt, loadTurnSkills, type SkillRegistry } from "../skills/index.js";
import { isCoreSkill, matchSkills } from "./thread-router.js";
import type { ThreadRow, ThreadService } from "./threads.js";

/** Only selected Jait workflows are read eagerly. Other worker skills stay on demand. */
export async function loadWorkerSkills(
  registry: SkillRegistry | undefined,
  thread: Pick<ThreadRow, "userId" | "personaAgentId" | "skillIds">,
  threads: Pick<ThreadService, "getPersonaAgent">,
  message: string,
) {
  const empty = { block: null, loaded: [], discoverable: [] };
  if (!registry || thread.skillIds?.length === 0) return empty;

  let allowed = registry.listEnabled();
  if (thread.personaAgentId) {
    if (!thread.userId) return empty;
    const profile = threads.getPersonaAgent(thread.personaAgentId, thread.userId);
    if (!profile || profile.paused === true) return empty;
    if (profile.usesAllSkills !== true) {
      const ids = new Set(Array.isArray(profile.skillIds) ? profile.skillIds : []);
      allowed = allowed.filter(skill => ids.has(skill.id));
    }
  }

  // A non-null list is both a set of pins and the thread's allow-list.
  const selectedIds = new Set(thread.skillIds ?? matchSkills(message, allowed));
  const selected = allowed.filter(skill => selectedIds.has(skill.id));
  const discoverable = selected.filter(skill => !isCoreSkill(skill.id));
  const { loaded, block } = await loadTurnSkills(selected.filter(skill => registry.isBundledCore(skill)));
  return {
    loaded, discoverable,
    block: [block, formatSkillsForPrompt(discoverable)].filter(Boolean).join("\n\n") || null,
  };
}
