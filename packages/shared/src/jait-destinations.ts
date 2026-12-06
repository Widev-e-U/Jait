import { JAIT_PAGES, type JaitPageId } from "./capability-catalog.js";
import { parseJaitRenderedLink } from "./jait-link.js";

interface DestinationDefinition {
  pageId: JaitPageId;
  title: string;
  parameters: Readonly<Record<string, string>>;
  query?: Readonly<Record<string, string>>;
  path?: string;
}

/** Stable names for destinations that a client can open directly. */
export const JAIT_DESTINATIONS = {
  "chat.session": { pageId: "chat", title: "Chat session", path: "/chat", parameters: { sessionId: "Chat session ID" } },
  "chat.change": { pageId: "chat", title: "Recorded tool change", path: "/chat", parameters: { sessionId: "Chat session ID", changeId: "Change record ID" } },
  "threads.thread": { pageId: "threads", title: "Execution thread", parameters: { threadId: "Thread ID" } },
  "messenger.room": { pageId: "messenger", title: "Messenger conversation", parameters: { roomId: "Messenger room ID" } },
  "agents.profile": { pageId: "agents", title: "Agent profile and reporting line", parameters: { agentId: "Agent profile ID" }, query: { agentTab: "profile" } },
  "agents.team": { pageId: "agents", title: "Team chat and members", parameters: { teamRoom: "Team room ID" }, query: { panel: "team-chats" } },
  "settings.channel": { pageId: "settings", title: "Messaging channel settings", parameters: { channelId: "Channel ID" }, query: { tab: "channels" } },
  "email.settings": { pageId: "settings", title: "Email accounts and app credentials", parameters: {}, query: { tab: "email" } },
  "email.account": { pageId: "settings", title: "Email account settings", parameters: { accountId: "Email account ID" }, query: { tab: "email" } },
  "email.signature": { pageId: "settings", title: "Email account signature", parameters: { accountId: "Email account ID" }, query: { tab: "email", section: "signature" } },
  "email.message": { pageId: "email", title: "Mailbox message", parameters: { accountId: "Email account ID", messageId: "Provider message ID" } },
  "todo.item": { pageId: "todo", title: "Repository todo", parameters: { repoId: "Repository ID", todoId: "Todo ID" } },
  "jobs.job": { pageId: "jobs", title: "Scheduled job configuration", parameters: { jobId: "Job ID" } },
  "jobs.run": { pageId: "jobs", title: "Scheduled job run", parameters: { jobId: "Job ID", runId: "Run ID" } },
} as const satisfies Record<string, DestinationDefinition>;

export type JaitDestinationId = keyof typeof JAIT_DESTINATIONS;
export type JaitDestinationParameters<Id extends JaitDestinationId> = {
  [Key in keyof (typeof JAIT_DESTINATIONS)[Id]["parameters"]]: string;
};

export function listJaitDestinations(pageId?: JaitPageId) {
  return Object.entries(JAIT_DESTINATIONS).flatMap(([id, value]) => {
    const definition: DestinationDefinition = value;
    if (pageId && definition.pageId !== pageId) return [];
    return [{ id: id as JaitDestinationId, pageId: definition.pageId, title: definition.title, parameters: definition.parameters,
      path: definition.path ?? JAIT_PAGES[definition.pageId].path, query: definition.query }];
  });
}

function getDestinationDefinition(id: string): DestinationDefinition | undefined {
  return Object.hasOwn(JAIT_DESTINATIONS, id) ? JAIT_DESTINATIONS[id as JaitDestinationId] : undefined;
}

function isDestinationParameter(value: unknown): value is string {
  return typeof value === "string" && value.length <= 512 && value.trim().length > 0 && value !== "." && value !== ".." && !/\p{Cc}/u.test(value);
}

/** Validate input from tools before encoding an href. */
export function resolveJaitDestination(id: string, input: unknown): string | null {
  const definition = getDestinationDefinition(id);
  if (!definition || !input || typeof input !== "object" || Array.isArray(input)) return null;
  const values = input as Record<string, unknown>;
  const keys = Object.keys(definition.parameters);
  if (Object.keys(values).length !== keys.length) return null;
  const query = new URLSearchParams(definition.query);
  for (const key of keys) {
    const value = values[key];
    if (!Object.hasOwn(values, key) || !isDestinationParameter(value)) return null;
    query.set(key, value);
  }
  const path = definition.path ?? JAIT_PAGES[definition.pageId].path;
  const href = query.size ? `${path}?${query}` : path;
  return href.length <= 4096 ? href : null;
}

export function jaitDestinationHref<Id extends JaitDestinationId>(id: Id, parameters: JaitDestinationParameters<Id>) {
  return resolveJaitDestination(id, parameters);
}

export function jaitDestinationLink<Id extends JaitDestinationId>(id: Id, parameters: JaitDestinationParameters<Id>, label: string) {
  return parseJaitRenderedLink({ href: jaitDestinationHref(id, parameters), label });
}

/** Add a destination to tool data while preserving the original result fields. */
export function withJaitDestination<Data extends object, Id extends JaitDestinationId>(data: Data, id: Id, parameters: JaitDestinationParameters<Id>, label: string) {
  const link = jaitDestinationLink(id, parameters, label);
  return link ? { ...data, destinationLinks: [link] } : data;
}

/** Read destinations from the URL using the same parameters and fixed selectors as the gateway. */
export function matchJaitDestination<Id extends JaitDestinationId>(id: Id, location: { pathname: string; search: string }): JaitDestinationParameters<Id> | null {
  const definition: DestinationDefinition = JAIT_DESTINATIONS[id];
  const pagePath = JAIT_PAGES[definition.pageId].path;
  if (location.pathname !== pagePath && location.pathname !== definition.path) return null;
  const query = new URLSearchParams(location.search);
  for (const [key, value] of Object.entries(definition.query ?? {})) {
    if (query.getAll(key).length !== 1 || query.get(key) !== value) return null;
  }
  const parameters = Object.entries(definition.parameters).flatMap(([key]) => {
    const value = query.get(key);
    return query.getAll(key).length === 1 && isDestinationParameter(value) ? [[key, value]] : [];
  });
  if (parameters.length !== Object.keys(definition.parameters).length) return null;
  return Object.fromEntries(parameters) as JaitDestinationParameters<Id>;
}
