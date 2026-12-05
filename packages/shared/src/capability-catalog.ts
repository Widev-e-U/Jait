/**
 * Product page contract. Every routable Jait page is declared here.
 * Navigation and agent discovery consume this same registry: adding a page
 * requires an explanation, user outcomes, and tool references (or an explicit
 * UI-only outcome). Tools themselves are resolved live by the gateway.
 */
export type JaitPageFeature = { id: string; description: string } & (
  | { toolRefs: readonly [string, ...string[]]; uiOnlyReason?: never }
  | { toolRefs: readonly []; uiOnlyReason: string }
);
export interface JaitPageContract {
  title: string;
  path: string;
  description: string;
  examples: readonly string[];
  features: readonly JaitPageFeature[];
  /** Supported URL parameters for agent links and shareable page searches. */
  queryParameters?: Readonly<Record<string, string>>;
  /** New tools in these namespaces automatically join the page. */
  toolPrefixes: readonly string[];
}
export const JAIT_PAGES = {
  chat: {
    queryParameters: {
      q: "Search personal chats and projects in the sidebar.",
      projectsQ: "Search the projects-only sidebar.",
    },
    title: "Chat", path: "/",
    description: "Ask Jait to work in a personal or project conversation, use tools, and inspect the results.",
    examples: ["Start a chat", "Find a prior conversation", "Run a command in this project"],
    features: [{ id: "diagrams", description: "Render Mermaid diagrams directly in chat with preserved source and visible parse errors.", toolRefs: ["diagram.render"] },
      { id: "navigation", description: "Render an explicit link to where a Jait change happened.", toolRefs: ["jait.link"] },
      { id: "goal_loop", description: "Continue a chat towards an explicit goal across turns, with progress, verification evidence, pause/resume and quiet completion notifications.", toolRefs: ["loop.goal", "loop.status", "loop.check", "loop.pause", "loop.resume"] },
      { id: "project_chat", description: "Create a separate project chat and start it with an initial message.", toolRefs: ["project.chat.create"] },
      { id: "chat_control", description: "Check, send, queue, steer or stop messages in another existing chat.", toolRefs: ["chat.control"] },
      { id: "attachments", description: "Find and read original uploads in this chat, or save an exact copy for local processing.", toolRefs: ["chat.attachment.list", "chat.attachment.read", "chat.attachment.save"] },
      { id: "history", description: "Search persisted conversations and inspect exact chat traces.", toolRefs: ["session.search", "chat.traces"] },
      { id: "workspace", description: "Read, edit, search, execute, and preview work in the active project.", toolRefs: ["read", "edit", "search", "jait.terminal", "browser.open"] }],
    toolPrefixes: ["loop.", "chat.", "session.", "file.", "terminal.", "preview.", "browser.", "web.", "project.", "surface.", "screen.", "voice.", "architecture."],
  },
  messenger: {
    queryParameters: { q: "Filter conversations by name or network.", messageQ: "Search loaded decrypted message text; bounded to 50 joined rooms, not complete history.", service: "Filter conversations by exact service label, e.g. WhatsApp.", filter: "Chat list filter: unread, direct, groups or hidden; omit for all. Combine with q and service.", roomId: "Select a Matrix conversation.", homeserver: "Prefill existing Matrix homeserver sign-in; no credentials.", username: "Optional Matrix username to prefill." },
    title: "Messenger", path: "/messenger",
    description: "Read and reply to personal conversations through a Matrix homeserver and installed bridges. This inbox is independent of AI chat and assistant channels.",
    examples: ["Open my messenger", "Connect a Matrix account", "Read bridged conversations"],
    features: [{ id: "inbox", description: "Gateway-owned Matrix connection shared across signed-in Jait devices, with encrypted messages, attachments, invitations, search, and bridge setup conversations. Login, sync, and encryption keys persist on the gateway. Assistant access explicitly shares requested messages with the configured model. Bridge coverage depends on the installed adapter; Teams tenant support is not guaranteed.", toolRefs: ["messenger.connect", "messenger.status", "messenger.rooms", "messenger.messages", "messenger.attachment", "messenger.search", "messenger.send", "messenger.open"] }],
    toolPrefixes: ["messenger."],
  },
  agents: {
    queryParameters: {
      panel: "Use team-chats to open the team chats panel.",
      teamQ: "Filter team chats by name; use panel=team-chats.",
      agentQ: "Search agents in the new team chat dialog; use panel=team-chats.",
    },
    title: "Agents", path: "/agents",
    description: "Manage persistent Jait people and teams: profiles, personas, roles, reporting lines, providers, models, repositories, skills, and tool preferences. These are saved agents from the Agents page, distinct from temporary execution workers.",
    examples: ["Set up a Scrum team", "Create an agent", "Give the developer a manager", "Pause an agent", "Assign skills to my team"],
    features: [{ id: "profiles", description: "List, inspect, create, update, pause, and delete persistent agent profiles and configure reporting relationships.", toolRefs: ["agent.profiles.inspect", "agent.profiles"] },
      { id: "team_chat", description: "Named team chats with selected agent membership, a room list and avatar grid on the Agents page, existing hierarchy rooms, addressed handoffs, user participation, and neutral source-chat relays.", toolRefs: ["team.chat"] },
      { id: "work", description: "Run work using a saved personaAgentId; use cron tools for executable schedules. Profile schedules and tasks describe preferences; saving a profile alone does not launch work.", toolRefs: ["thread.control", "cron.add", "cron.update"] }],
    toolPrefixes: ["agent.profiles", "team."],
  },
  threads: {
    title: "Threads", path: "/threads",
    description: "Create, start, resume, interrupt, and review execution threads, including work assigned to saved agents.",
    examples: ["Start work for this agent", "Review a thread", "Create a pull request from a thread"],
    features: [{ id: "execution", description: "Control execution and review activities using thread IDs or saved personaAgentId values.", toolRefs: ["thread.control"] }],
    toolPrefixes: ["thread.", "agent.", "swarm."],
  },
  pulls: {
    title: "Pull Requests", path: "/pulls",
    description: "Inspect repository pull requests and prepare changes for review.",
    examples: ["Show my pull requests", "Create a PR from this thread"],
    features: [{ id: "review", description: "Prepare a pull request from completed thread work.", toolRefs: ["thread.control"] }],
    toolPrefixes: ["github.", "git."],
  },
  todo: {
    queryParameters: {
      q: "Search todos by text, tag, status, or date.",
    },
    title: "Todo", path: "/todo",
    description: "Manage saved follow-up tasks across chats and track multi-step work.",
    examples: ["Save a task for later", "Show my todos"],
    features: [{ id: "tasks", description: "List, add, update, and remove durable todos.", toolRefs: ["jait.todos"] }],
    toolPrefixes: ["jait.todos", "todo"],
  },
  email: {
    queryParameters: {
      q: "Provider mail search query (Gmail syntax or Outlook search); applied automatically on navigation.",
      accountId: "Connected mailbox account ID.",
      folder: "Mailbox folder or label; defaults to inbox.",
    },
    title: "Email", path: "/emails",
    description: "Read and organize mail using connected accounts and available channel tools.",
    examples: ["Read my email", "Show mail accounts"],
    features: [
      { id: "mail", description: "Connect multiple Gmail, Outlook or secure IMAP/SMTP accounts, manage account signatures, save mailbox drafts, and render messages in chat. Account setup requires the Email page; drafting, sending, and deletion use tool consent checks.", toolRefs: ["email_accounts", "email_list", "email_read", "email_view", "email_draft", "email_send", "email_tag", "email_delete", "email_folders"] },
      { id: "outlook-drafts", description: "Edit or send Outlook drafts, save replies and forwards in a conversation, and transfer attachments between Outlook and a project.", toolRefs: ["email_conversation_draft", "email_draft_update", "email_draft_send", "email_attachments", "email_attachment_save", "email_draft_attachment_add", "email_draft_attachment_remove"] },
      { id: "outlook-organization", description: "Organize Outlook folders and messages, including archiving, read state and follow-up flags.", toolRefs: ["email_folder_create", "email_folder_rename", "email_folder_move", "email_folder_copy", "email_folder_delete", "email_message_transfer", "email_message_transfer_many", "email_message_state"] },
      { id: "outlook-rules", description: "Manage server-side Outlook inbox rules. Microsoft may require reconnecting Outlook to grant access to mailbox settings.", toolRefs: ["email_rules", "email_rule_create", "email_rule_update", "email_rule_delete"] },
    ],
    toolPrefixes: ["email.", "mail.", "gmail.", "outlook.", "himalaya."],
  },
  calendar: {
    title: "Calendar", path: "/calendar",
    description: "View and manage calendar events using connected calendar accounts.",
    examples: ["Show my calendar", "Find an upcoming event"],
    features: [{ id: "events", description: "Use available connected calendar adapters.", toolRefs: [], uiOnlyReason: "Calendar tool availability depends on connected accounts." }],
    toolPrefixes: ["calendar."],
  },
  memory: {
    title: "Memory", path: "/memory",
    description: "Inspect and maintain durable memories, preferences, and reminders. Saved memory is separate from persisted chat history.",
    examples: ["What do you remember", "Save this preference", "Find my reminders", "Enter an API key privately and write it into a file"],
    features: [
      { id: "memories", description: "Search, save, list, and remove durable context.", toolRefs: ["memory.search", "memory.save", "memory.list"] },
      { id: "secrets", description: "Save credentials in the encrypted vault and approve private API key writes to files.", toolRefs: ["file.write_secret"] },
    ],
    toolPrefixes: ["memory.", "reminder."],
  },
  jobs: {
    title: "Jobs", path: "/jobs",
    description: "Manage scheduled and recurring work and inspect job execution.",
    examples: ["Schedule a task", "Pause a recurring job", "Show scheduled work"],
    features: [{ id: "schedules", description: "Create, update, list, and remove executable scheduled jobs.", toolRefs: ["cron.add", "cron.update", "cron.list", "cron.remove"] }],
    toolPrefixes: ["cron.", "job.", "scheduler.", "taskflow."],
  },
  network: {
    title: "Network", path: "/network",
    description: "Discover connected nodes and authorized network assets, manage assessment scopes, inspect evidence and findings, and verify improvements.",
    examples: ["Show my network", "Assess an authorized host", "Inspect connected nodes"],
    features: [{ id: "discovery", description: "Discover assets and inspect network state.", toolRefs: ["network.scan"] },
      { id: "assessment", description: "Use registered security tools with their scope and consent requirements.", toolRefs: ["security.scope.get", "security.results.show"] }],
    toolPrefixes: ["network.", "security.", "node.", "ssh."],
  },
  settings: {
    queryParameters: {
      q: "Search settings across tabs; overrides saved search, including q= to clear.",
      tab: "Settings tab: general, voice, api, tools, extensions, skills, email, channels, nodes, shortcuts, usage, activity, changelog.",
      toolsQ: "Filter tools; use tab=tools.",
      extensionsQ: "Filter extensions; use tab=extensions.",
      skillsQ: "Filter installed skills; use tab=skills&skillsTab=installed.",
      marketplaceQ: "Search ClawHub; use tab=skills&skillsTab=marketplace.",
      skillsTab: "Skills subtab: installed or marketplace.",
    },
    title: "Settings", path: "/settings",
    description: "Configure Jait, providers, models, tool policies, skills, plugins, channels, and gateway services.",
    examples: ["Configure Jait", "Show tools", "Connect a provider", "Manage skills"],
    features: [
      { id: "account", description: "Read and update account preferences, provider defaults, tool availability, and API or voice options.", toolRefs: ["settings.get", "settings.update"] },
      { id: "discovery", description: "Inspect available tools and the live product capability catalog.", toolRefs: ["jait.catalog", "tools.search", "tools.list"] },
    ],
    toolPrefixes: ["gateway.", "provider.", "model.", "tools.", "skill.", "skills.", "plugin.", "channels.", "os.", "decision.", "jait.catalog"],
  },
} as const satisfies Record<string, JaitPageContract>;

export type JaitPageId = keyof typeof JAIT_PAGES;
export const JAIT_PAGE_IDS = Object.keys(JAIT_PAGES) as JaitPageId[];
export interface JaitPageLink { pageId: JaitPageId; title: string; href: string }

export function jaitPageLink(pageId: JaitPageId): JaitPageLink {
  const page = JAIT_PAGES[pageId];
  return { pageId, title: page.title, href: page.path };
}

/** Exact matches precede prefixes so persistent agent profiles never map to workers. */
export function getToolPageId(name: string, category?: string): JaitPageId | undefined {
  const prefixes = JAIT_PAGE_IDS.flatMap((id) => JAIT_PAGES[id].toolPrefixes.map((prefix) => ({ id, prefix })));
  const match = prefixes.sort((a, b) => b.prefix.length - a.prefix.length).find(({ prefix }) => name.startsWith(prefix));
  if (match) return match.id;
  for (const id of JAIT_PAGE_IDS) {
    if (JAIT_PAGES[id].features.some((feature) => (feature.toolRefs as readonly string[]).includes(name))) return id;
  }
  const categories: Record<string, JaitPageId> = {
    terminal: "chat", filesystem: "chat", surfaces: "chat", screen: "chat", browser: "chat", web: "chat",
    voice: "chat", agent: "threads", scheduler: "jobs", memory: "memory", network: "network",
    channels: "settings", gateway: "settings", os: "settings", meta: "settings", external: "settings",
  };
  return category ? categories[category] : undefined;
}

/** Shared membership rule used by agent discovery and the visual catalogue. */
export function isJaitPageTool(tool: { name: string; page?: JaitPageId; category?: string }, pageId: JaitPageId): boolean {
  return (tool.page ?? getToolPageId(tool.name, tool.category)) === pageId
    || JAIT_PAGES[pageId].features.some((feature) => (feature.toolRefs as readonly string[]).includes(tool.name));
}
