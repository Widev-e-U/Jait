/**
 * Thread Router — shared skill-matching and classification helpers.
 *
 * Classifies the user's task and matches skills for chat and thread
 * turn selection.
 *
 * A routing plan is classification metadata only. It is never injected
 * into a thread prompt: threads are sessions and receive the user's
 * message as written, exactly like chat turns.
 */

import type { RoutingPlan, ThreadIntent, ExecutionTopology } from "@jait/shared/types";
import type { Skill } from "../skills/index.js";
import routing from "./core-skill-routing.json" with { type: "json" };

// ── Intent classification ────────────────────────────────────────────

interface IntentSignal {
  intent: ThreadIntent;
  /** Keywords or patterns that trigger this intent. */
  patterns: RegExp[];
  /** Weight boost when matched — higher = stronger signal. */
  weight: number;
}

const INTENT_SIGNALS: IntentSignal[] = [
  {
    intent: "debugging",
    patterns: [
      /\b(fix|bug|error|crash|broken|fail|exception|stack\s?trace|debug|diagnos|troubleshoot|not\s+working|issue|wrong|unexpected)\b/i,
    ],
    weight: 1.2,
  },
  {
    intent: "coding",
    patterns: [
      /\b(implement|create|build|add|write|refactor|extract|rename|move|delete|remove|update|change|modify|feature|component|function|class|module|endpoint|route|api|test|spec|migrate)\b/i,
    ],
    weight: 1.0,
  },
  {
    intent: "review",
    patterns: [
      /\b(review|audit|check|inspect|assess|evaluate|quality|lint|analyze|PR|pull\s+request|code\s+review|security\s+review)\b/i,
    ],
    weight: 1.1,
  },
  {
    intent: "research",
    patterns: [
      /\b(research|investigate|compare|explore|find\s+out|how\s+does|what\s+is|explain|understand|look\s+into|learn|documentation|docs)\b/i,
    ],
    weight: 1.0,
  },
  {
    intent: "planning",
    patterns: [
      /\b(plan|design|architect|breakdown|decompos|structure|organiz|strateg|roadmap|milestone|spec|rfc|proposal)\b/i,
    ],
    weight: 1.1,
  },
  {
    intent: "devops",
    patterns: [
      /\b(deploy|CI\/CD|pipeline|docker|container|kubernetes|k8s|terraform|infra|server|hosting|monitoring|release|publish)\b/i,
    ],
    weight: 1.1,
  },
  {
    intent: "data",
    patterns: [
      /\b(data|dataset|csv|json|sql|query|transform|ETL|analysis|analytics|chart|graph|visualization|parse|scrape)\b/i,
    ],
    weight: 1.0,
  },
];

function classifyIntent(message: string): { intent: ThreadIntent; confidence: number } {
  const scores = new Map<ThreadIntent, number>();

  for (const signal of INTENT_SIGNALS) {
    for (const pattern of signal.patterns) {
      const matches = message.match(new RegExp(pattern, "gi"));
      if (matches) {
        const current = scores.get(signal.intent) ?? 0;
        scores.set(signal.intent, current + matches.length * signal.weight);
      }
    }
  }

  if (scores.size === 0) {
    return { intent: "general", confidence: 0.3 };
  }

  let bestIntent: ThreadIntent = "general";
  let bestScore = 0;
  let totalScore = 0;

  for (const [intent, score] of scores) {
    totalScore += score;
    if (score > bestScore) {
      bestScore = score;
      bestIntent = intent;
    }
  }

  const confidence = Math.min(bestScore / Math.max(totalScore, 1), 1);
  return { intent: bestIntent, confidence };
}

// ── Skill matching ───────────────────────────────────────────────────

type RoutingSkill = Pick<Skill, "id" | "name" | "description">;

const domains = routing.domains.map(domain => ({
  ...domain,
  topic: new RegExp(domain.topic, "i"),
  ignore: domain.ignore ? new RegExp(domain.ignore, "gi") : undefined,
  ignoreWhen: domain.ignoreWhen && {
    selected: domain.ignoreWhen.selected, pattern: new RegExp(domain.ignoreWhen.pattern, "gi"),
  },
  action: new RegExp(domain.action, "i"),
}));
const coreIds = new Set(domains.map(domain => domain.id));

export function isCoreSkill(id: string): boolean {
  return coreIds.has(id);
}

// Mask ambiguous phrases only for the affected workflow. "Messenger inbox
// and email" still has an independent email request.
function matchesTopic(domain: typeof domains[number], text: string, chosen?: ReadonlySet<string>) {
  const mask = domain.ignoreWhen;
  const clean = mask && chosen?.has(mask.selected) ? text.replace(mask.pattern, " ") : text;
  return domain.topic.test(domain.ignore ? clean.replace(domain.ignore, " ") : clean);
}

/** Discovery offers matches even without an action, but never loads their instructions. */
export function coreSkillTopics(query: string): Set<string> {
  return new Set(domains.filter(domain => matchesTopic(domain, query)).map(domain => domain.id));
}

const alternatives = new Set(domains.flatMap(domain => [...domain.alternatives, ...domain.shared]));
const request = new RegExp(routing.request, "g");

/** Normalize a skill name/id to a slash-command token (kebab-case). */
function skillSlug(value: string): string {
  return value
    .toLowerCase()
    .trim()
    .replace(/[\s_]+/g, "-")
    .replace(/[^a-z0-9-]/g, "");
}

/**
 * Extract explicit `/skill-id` invocations from a message.
 * The slash-command picker in the composer inserts these tokens, so a user
 * can deterministically request a skill by typing `/`. Tokens must appear at
 * the start of the message or after whitespace to avoid matching paths/URLs.
 */
function skillRequests(message: string, skills: RoutingSkill[]) {
  const tokens = new Set<string>();
  const re = /(?:^|\s)\/([a-z0-9][a-z0-9-]*)(?![a-z0-9_/\\-]|\.\w)/gi;
  let m: RegExpExecArray | null;
  while ((m = re.exec(message)) !== null) {
    if (m[1]) tokens.add(m[1].toLowerCase());
  }
  // A named request for an alternative must match its exact ID. A mention alone is insufficient.
  const named = new Set<string>();
  for (const [, id] of message.toLowerCase().matchAll(request)) {
    if (id && alternatives.has(id)) named.add(id);
  }
  const explicit: string[] = [];
  if (tokens.size === 0 && named.size === 0) return { explicit, chosen: named };

  // A display-name collision must not inject another skill into a reserved command.
  const aliases = new Set([...tokens].filter(token => !coreIds.has(token) && !alternatives.has(token)));
  for (const skill of skills) {
    if (named.has(skill.id) || tokens.has(skill.id) || aliases.has(skillSlug(skill.id)) || aliases.has(skillSlug(skill.name))) {
      explicit.push(skill.id);
    }
  }
  // An unavailable request must not silently switch to another integration.
  return { explicit, chosen: new Set([...explicit, ...tokens, ...named]) };
}

export function matchExplicitSkillInvocations(message: string, skills: RoutingSkill[]): string[] {
  return skillRequests(message, skills).explicit;
}

// Generic operations are shared by many unrelated app skills; they are not
// evidence that the user wants that application. Count distinct whole tokens.
const SKILL_GENERIC_WORDS = new Set([
  "the", "and", "for", "with", "from", "when", "use", "using", "via", "this", "that", "into", "your", "own",
  "read", "write", "create", "edit", "delete", "search", "find", "file", "files", "tool", "tools",
  "cli", "api", "local", "content", "result", "results", "manage", "list", "show", "view", "move",
  "notes", "data", "input", "output", "code", "task", "tasks", "run", "check", "inspect", "verify",
  "start", "stop", "continue", "unfinished", "saved", "previous", "process", "terminated", "gateway", "conversation", "activity", "progress", "completed", "partial", "response", "turn", "session", "work", "call", "calls",
]);
function skillWords(text: string): Set<string> {
  return new Set((text.toLowerCase().match(/[a-z0-9]+/g) ?? [])
    .map(word => word.length > 4 && word.endsWith("s") ? word.slice(0, -1) : word)
    .filter(word => word.length > 2 && !SKILL_GENERIC_WORDS.has(word)));
}
const MIN_AUTO_SKILL_SCORE = 2;
/** Stricter keyword threshold for loading a skill into a chat turn when System One is unavailable. */
export const MIN_TURN_SKILL_SCORE = 4;
const MAX_AUTO_SKILLS = 2;

/** The ranker can judge a topic alone. Without it, require both a topic and an action. */
function skillCandidates<T extends RoutingSkill>(
  message: string, skills: T[], minScore: number | null, pinned: readonly string[] = [],
) {
  const { explicit, chosen } = skillRequests(message, skills);
  for (const id of pinned) chosen.add(id);
  const blocked = new Set(["goal-driven-work", ...explicit]);
  const selectedCore = new Set([...chosen].filter(isCoreSkill));
  const clean = message.replace(/\S*[\/\\]\S+|\b\S+\.(?:txt|json|jsonl|ts|js|mjs|md)\b/g, " ");
  for (const domain of domains) {
    const relevant = matchesTopic(domain, clean, chosen);
    // Keep multi-purpose integrations eligible outside their overlapping domains.
    for (const id of domain.alternatives) blocked.add(id);
    if (relevant) for (const id of domain.shared) blocked.add(id);
    if (!relevant || (minScore !== null && !domain.action.test(clean))
      || domain.alternatives.some(id => chosen.has(id)) || domain.shared.some(id => chosen.has(id))) {
      blocked.add(domain.id);
    }
  }

  const words = skillWords(clean);
  const preferred: T[] = [];
  const matched: { skill: T; score: number }[] = [];
  for (const skill of skills) {
    if (blocked.has(skill.id)) continue;
    if (coreIds.has(skill.id)) {
      preferred.push(skill);
      continue;
    }
    // Arguments after /email must not reintroduce a plugin also named Email.
    if (selectedCore.size && (selectedCore.has(skillSlug(skill.id)) || selectedCore.has(skillSlug(skill.name)))) continue;
    const descWords = skillWords(skill.description);
    const nameWords = skillWords(skill.name);
    let score = 0;
    for (const word of descWords) if (words.has(word) && !nameWords.has(word)) score++;
    for (const word of nameWords) if (words.has(word)) score += 2;
    if (score >= (minScore ?? 1)) matched.push({ skill, score });
  }

  if (minScore !== null) matched.sort((a, b) => b.score - a.score);
  return { explicit, candidates: [...preferred, ...matched.map(m => m.skill)] };
}

export function matchSkills(
  message: string, skills: RoutingSkill[], minScore = MIN_AUTO_SKILL_SCORE, pinned: readonly string[] = [],
): string[] {
  const { explicit, candidates } = skillCandidates(message, skills, minScore, pinned);
  return [...explicit, ...candidates.slice(0, MAX_AUTO_SKILLS).map(skill => skill.id)];
}

export function turnSkillShortlist<T extends RoutingSkill>(message: string, skills: T[]) {
  return skillCandidates(message, skills, null);
}

/** Apply priority only to candidates that passed the relevance check. */
export function selectRankedTurnSkills(
  shortlist: { explicit: string[]; candidates: RoutingSkill[] }, ranked: RoutingSkill[],
): string[] {
  const eligible = new Set(shortlist.candidates.map(skill => skill.id));
  const accepted = ranked.filter(skill => eligible.has(skill.id))
    .sort((a, b) => Number(coreIds.has(b.id)) - Number(coreIds.has(a.id)));
  return [...shortlist.explicit, ...accepted.slice(0, MAX_AUTO_SKILLS).map(skill => skill.id)];
}

// ── Topology detection ───────────────────────────────────────────────

function detectTopology(
  message: string,
  intent: ThreadIntent,
): { topology: ExecutionTopology; subtasks?: string[] } {
  // For now, detect obvious multi-part tasks
  // Phase 2 will use LLM-based decomposition
  const lines = message.split("\n").filter((l) => l.trim());

  // Check for numbered lists or bullet points indicating subtasks
  const listItems = lines.filter((l) => /^\s*(?:\d+[.)]\s|-\s|\*\s|•\s)/.test(l));

  if (listItems.length >= 3 && (intent === "coding" || intent === "planning")) {
    return {
      topology: "delegated",
      subtasks: listItems.map((l) => l.replace(/^\s*(?:\d+[.)]\s|-\s|\*\s|•\s)/, "").trim()),
    };
  }

  // Multi-file or multi-component tasks
  if (intent === "coding" && /\b(and|also|plus|additionally)\b/i.test(message) && message.length > 300) {
    return { topology: "delegated" };
  }

  return { topology: "single" };
}

// ── Main router function ─────────────────────────────────────────────

export interface RouteThreadOptions {
  /** The user's first message / task description. */
  message: string;
  /** Available skills from the registry. */
  availableSkills: Skill[];
  /** Skills already pinned on the thread (user-selected). */
  pinnedSkillIds?: string[] | null;
  /** The thread kind (delivery vs delegation). */
  kind?: "delivery" | "delegation";
  /** Repository strategy text, if any. */
  repoStrategy?: string | null;
}

/**
 * Route a thread — classify intent, match skills, determine topology.
 * This is a synchronous, heuristic-based router (Phase 1).
 * Phase 2 will add an optional LLM classification pass for ambiguous cases.
 */
export function routeThread(options: RouteThreadOptions): RoutingPlan {
  const { message, availableSkills, pinnedSkillIds, kind } = options;

  // Classify intent
  const { intent } = classifyIntent(message);

  // Match skills from description
  const autoSkillIds = matchSkills(message, availableSkills, MIN_AUTO_SKILL_SCORE, pinnedSkillIds ?? []);

  // Merge with pinned skills (pinned take priority)
  const pinnedSet = new Set(pinnedSkillIds ?? []);
  const suggestedSkillIds = [
    ...pinnedSet,
    ...autoSkillIds.filter((id) => !pinnedSet.has(id)),
  ];

  // Determine topology
  const { topology, subtasks } = kind === "delegation"
    ? { topology: "single" as const, subtasks: undefined }
    : detectTopology(message, intent);

  // Build reason
  const reason = buildReason(intent, topology, suggestedSkillIds, availableSkills);

  return {
    intent,
    reason,
    suggestedSkillIds,
    topology,
    subtasks,
    routedAt: new Date().toISOString(),
  };
}

function buildReason(
  intent: ThreadIntent,
  topology: ExecutionTopology,
  skillIds: string[],
  skills: Skill[],
): string {
  const intentLabel: Record<ThreadIntent, string> = {
    coding: "code implementation",
    debugging: "debugging/troubleshooting",
    research: "research/investigation",
    review: "code review/assessment",
    planning: "planning/architecture",
    devops: "DevOps/infrastructure",
    data: "data processing",
    general: "general task",
  };

  const parts: string[] = [`Classified as ${intentLabel[intent]}.`];

  if (skillIds.length > 0) {
    const names = skillIds
      .map((id) => skills.find((s) => s.id === id)?.name)
      .filter(Boolean)
      .slice(0, 3);
    if (names.length > 0) {
      parts.push(`Auto-activated skills: ${names.join(", ")}.`);
    }
  }

  if (topology === "delegated") {
    parts.push("Task has separable subtasks — helper threads recommended.");
  }

  return parts.join(" ");
}
