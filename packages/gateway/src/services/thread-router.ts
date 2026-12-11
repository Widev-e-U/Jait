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
export function matchExplicitSkillInvocations(message: string, skills: Skill[]): string[] {
  if (skills.length === 0) return [];
  const tokens = new Set<string>();
  const re = /(?:^|\s)\/([a-z0-9][a-z0-9-]*)/gi;
  let m: RegExpExecArray | null;
  while ((m = re.exec(message)) !== null) {
    if (m[1]) tokens.add(m[1].toLowerCase());
  }
  if (tokens.size === 0) return [];

  const matched: string[] = [];
  for (const skill of skills) {
    if (tokens.has(skill.id.toLowerCase()) || tokens.has(skillSlug(skill.id)) || tokens.has(skillSlug(skill.name))) {
      matched.push(skill.id);
    }
  }
  return matched;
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

export function matchSkills(message: string, skills: Skill[], minScore = MIN_AUTO_SKILL_SCORE): string[] {
  if (skills.length === 0) return [];

  // Explicit `/skill-id` invocations always win and come first.
  const explicit = matchExplicitSkillInvocations(message, skills);

  // A directory such as notes/ or a source filename is not a skill request.
  const words = skillWords(message.replace(/\S*[\/\\]\S+|\b\S+\.(?:txt|json|jsonl|ts|js|mjs|md)\b/g, " "));
  const matched: { id: string; score: number }[] = [];

  for (const skill of skills) {
    if (explicit.includes(skill.id)) continue;
    const descWords = skillWords(skill.description);
    const nameWords = skillWords(skill.name);
    let score = 0;
    for (const word of descWords) if (words.has(word) && !nameWords.has(word)) score++;
    for (const word of nameWords) if (words.has(word)) score += 2;

    if (score >= minScore) {
      matched.push({ id: skill.id, score });
    }
  }

  // Return only high-confidence top matches — explicit invocations always lead.
  const keywordMatches = matched
    .sort((a, b) => b.score - a.score)
    .slice(0, MAX_AUTO_SKILLS)
    .map((m) => m.id);
  return [...explicit, ...keywordMatches];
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
  const autoSkillIds = matchSkills(message, availableSkills);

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
