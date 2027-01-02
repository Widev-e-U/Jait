/**
 * Product page contract. Every routable Jait page is declared here.
 * Navigation and agent discovery consume this same registry: adding a page
 * requires an explanation, user outcomes, and tool references (or an explicit
 * UI-only outcome). Tools themselves are resolved live by the gateway.
 */
export type JaitIntegration = "messenger" | "email" | "outlook" | "calendar" | "meetingRecording";
export type JaitAvailability = "available" | "needs-setup" | "restricted" | "unknown";

export const JAIT_INTEGRATION_SETUP = {
  messenger: { href: "/messenger", label: "Connect Matrix in Messenger" },
  email: { href: "/settings?tab=email", label: "Connect a mailbox" },
  outlook: { href: "/settings?tab=email", label: "Connect Outlook" },
  calendar: { href: "/settings?tab=email", label: "Connect a calendar" },
  meetingRecording: { href: "/settings?tab=voice&q=Parakeet", label: "Set up meeting recording" },
} as const satisfies Record<JaitIntegration, { href: string; label: string }>;

export type JaitPageFeature = {
  id: string;
  description: string;
  examples?: readonly string[];
  href?: string;
  integration?: JaitIntegration;
} & (
  | { toolRefs: readonly [string, ...string[]]; uiOnlyReason?: never }
  | { toolRefs: readonly []; uiOnlyReason: string }
);
export interface JaitPageContract {
  title: string;
  path: string;
  description: string;
  examples: readonly string[];
  features: readonly JaitPageFeature[];
  integration?: JaitIntegration;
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
      panel: "Use team-chats to open Team Chats.",
      teamRoom: "Select a team room within Team Chats.",
      teamQ: "Filter team chats by name within Team Chats.",
      agentQ: "Search agents in the new team chat dialog within Team Chats.",
    },
    title: "Chat", path: "/",
    description: "Ask Jait to work in a personal or project conversation, use tools, and inspect the results.",
    examples: ["Start a chat", "Find a prior conversation", "Run a command in this project"],
    features: [{ id: "camera", description: "Inspect local webcams, review YOLO setup, approve a snapshot or timed analysis and stop capture.", toolRefs: ["camera.inspect", "camera.plan", "camera.install", "camera.snapshot", "camera.live", "camera.stop"] },
      { id: "diagrams", description: "Render Mermaid diagrams directly in chat with preserved source and visible parse errors.", toolRefs: ["diagram.render"] },
      { id: "navigation", description: "Render an explicit link to where a Jait change happened.", toolRefs: ["jait.link"] },
      { id: "team_chat", href: "/?panel=team-chats",
        examples: ["Chat with my team", "Team chat", "Talk to my agents", "Mit meinem Team tratschen", "Mit meinem Team reden", "Mit meinen Agenten chatten"], description: "Open or create team chats with saved agents, address handoffs, and participate in room conversations.", toolRefs: ["team.chat"] },
      { id: "goal_loop", description: "Continue a chat towards an explicit goal across turns, with progress, verification evidence, pause/resume and quiet completion notifications.", toolRefs: ["loop.goal", "loop.status", "loop.check", "loop.pause", "loop.resume", "loop.progress"] },
      { id: "meeting_recording", integration: "meetingRecording", href: JAIT_INTEGRATION_SETUP.meetingRecording.href,
        description: "Record and transcribe a meeting in the Jait desktop or Android app with Parakeet and summarize it with your chat provider, then save the Markdown note in Memory.",
        examples: ["Record a meeting", "Transcribe a meeting", "Meeting aufnehmen", "Besprechung transkribieren", "Parakeet"],
        toolRefs: [], uiOnlyReason: "Start recordings using the native app’s meeting control." },
      { id: "project_chat", description: "Create a separate project chat and start it with an initial message.", toolRefs: ["project.chat.create"] },
      { id: "chat_control", description: "Check, send, queue, steer or stop messages in another existing chat.", toolRefs: ["chat.control"] },
      { id: "attachments", description: "Find and read original uploads in this chat, or save an exact copy for local processing.", toolRefs: ["chat.attachment.list", "chat.attachment.read", "chat.attachment.save"] },
      { id: "history", description: "Search persisted conversations and inspect exact chat traces.", toolRefs: ["session.search", "chat.traces"] },
      { id: "workspace", description: "Read, edit, search, execute, and preview work in the active project.", toolRefs: ["file.read", "file.patch", "search", "terminal.run", "browser.open"] }],
    toolPrefixes: ["camera.", "loop.", "chat.", "session.", "file.", "terminal.", "preview.", "browser.", "web.", "project.", "surface.", "screen.", "voice.", "architecture."],
  },
  messenger: {
    integration: "messenger",
    queryParameters: { q: "Filter conversations by name or network.", messageQ: "Search loaded decrypted message text; bounded to 50 joined rooms, not complete history.", service: "Filter conversations by exact service label, e.g. WhatsApp.", filter: "Chat list filter: unread, direct, groups or hidden; omit for all. Combine with q and service.", roomId: "Select a Matrix conversation.", homeserver: "Prefill existing Matrix homeserver sign-in; no credentials.", username: "Optional Matrix username to prefill." },
    title: "Messenger", path: "/messenger",
    description: "Read and reply to personal conversations through a Matrix homeserver and installed bridges. This inbox is independent of AI chat and assistant channels.",
    examples: ["Open my messenger", "Connect a Matrix account", "Read bridged conversations"],
    features: [{ id: "inbox", examples: ["Read my WhatsApp messages", "Open Messenger", "Connect Matrix", "WhatsApp-Nachrichten lesen", "Matrix verbinden"], description: "Gateway-owned Matrix connection shared across signed-in Jait devices, with encrypted messages, attachments, invitations, search, and bridge setup conversations. Login, sync, and encryption keys persist on the gateway. Assistant access explicitly shares requested messages with the configured model. Bridge coverage depends on the installed adapter; Teams tenant support is not guaranteed.", toolRefs: ["messenger.connect", "messenger.status", "messenger.recover", "messenger.rooms", "messenger.messages", "messenger.attachment", "messenger.search", "messenger.send", "messenger.open"] }],
    toolPrefixes: ["messenger."],
  },
  agents: {
    title: "Agents", path: "/agents",
    description: "Manage persistent Jait people and teams: profiles, personas, roles, reporting lines, providers, models, and repositories. Saved agents inherit enabled Jait skills and tools. These are saved agents from the Agents page, distinct from temporary execution workers.",
    examples: ["Set up a Scrum team", "Create an agent", "Give the developer a manager", "Pause an agent", "Change an agent’s role"],
    features: [{ id: "profiles", examples: ["Set up a Scrum team", "Create an agent", "Ein Team erstellen", "Einen Agenten anlegen"], description: "List, inspect, create, update, pause, and delete persistent agent profiles and configure reporting relationships.", toolRefs: ["agent.profiles.inspect", "agent.profiles"] },
      { id: "work", description: "Run work using a saved personaAgentId; use cron tools for executable schedules. Profile schedules and tasks describe preferences; saving a profile alone does not launch work.", toolRefs: ["thread.control", "cron.add", "cron.update"] }],
    toolPrefixes: ["agent.profiles"],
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
    integration: "email",
    queryParameters: {
      q: "Provider mail search query (Gmail syntax or Outlook search); applied automatically on navigation.",
      accountId: "Connected mailbox account ID.",
      folder: "Mailbox folder or label; defaults to inbox.",
    },
    title: "Email", path: "/emails",
    description: "Read and organize mail using connected accounts and available channel tools.",
    examples: ["Read my email", "Show mail accounts"],
    features: [
      { id: "mail", examples: ["Read my email", "Connect my mailbox", "E-Mails lesen", "Postfach verbinden"], description: "Read connected Gmail, Outlook or IMAP mailboxes, save mailbox drafts, and render messages in chat. Manage accounts and signatures in Settings → Mail & Calendar; drafting, sending, and deletion use tool consent checks.", toolRefs: ["email_accounts", "email_list", "email_read", "email_view", "email_draft", "email_send", "email_tag", "email_delete", "email_folders"] },
      { id: "outlook-drafts", integration: "outlook", description: "Edit or send Outlook drafts, save replies and forwards in a conversation, and transfer attachments between Outlook and a project.", toolRefs: ["email_conversation_draft", "email_draft_update", "email_draft_send", "email_attachments", "email_attachment_save", "email_draft_attachment_add", "email_draft_attachment_remove"] },
      { id: "outlook-organization", integration: "outlook", description: "Organize Outlook folders and messages, including archiving, read state and follow-up flags.", toolRefs: ["email_folder_create", "email_folder_rename", "email_folder_move", "email_folder_copy", "email_folder_delete", "email_message_transfer", "email_message_transfer_many", "email_message_state"] },
      { id: "outlook-rules", integration: "outlook", description: "Manage server-side Outlook inbox rules. Microsoft may require reconnecting Outlook to grant access to mailbox settings.", toolRefs: ["email_rules", "email_rule_create", "email_rule_update", "email_rule_delete"] },
    ],
    toolPrefixes: ["email.", "mail.", "gmail.", "outlook.", "himalaya."],
  },
  calendar: {
    integration: "calendar",
    title: "Calendar", path: "/calendar",
    description: "View and manage calendar events using connected calendar accounts.",
    examples: ["Show my calendar", "Find an upcoming event"],
    features: [{ id: "events", examples: ["Show my calendar", "Find a calendar event", "Kalender anzeigen", "Meine Termine sehen"], description: "Use available connected calendar adapters.", toolRefs: ["calendar_events", "calendar_list"] }],
    toolPrefixes: ["calendar.", "calendar_"],
  },
  memory: {
    title: "Memory", path: "/memory",
    description: "Inspect and maintain durable memories, preferences, and reminders. Saved memory is separate from persisted chat history.",
    examples: ["What do you remember", "Save this preference", "Find my reminders", "Enter an API key privately and write it into a file"],
    features: [
      { id: "memories", description: "Search, save, list, and remove durable context.", toolRefs: ["memory.search", "memory.save", "memory.list"] },
      { id: "secrets", description: "Save credentials in the encrypted vault and approve private API key writes to files.", toolRefs: ["file.write_secret"] },
      { id: "meeting-notes", description: "Browse and edit meeting notes in a Markdown tree.", href: "/memory?section=meetings", toolRefs: ["meeting.notes.list", "meeting.notes.read", "meeting.notes.update"] },
      { id: "biometric-data", description: "Read voice profile training status, set your speaker name, and control automatic collection of other meeting voices.", toolRefs: ["settings.get", "settings.update"] },
    ],
    queryParameters: { section: "Open the meetings section with section=meetings.", meeting: "Open a saved meeting note by ID." },
    toolPrefixes: ["memory.", "reminder."],
  },
  jobs: {
    title: "Jobs", path: "/jobs",
    description: "Manage scheduled and recurring work and inspect job execution.",
    examples: ["Schedule a task", "Pause a recurring job", "Show scheduled work"],
    features: [{ id: "schedules", examples: ["Show my scheduled jobs", "Pause a recurring job"], description: "Create, update, list, and remove executable scheduled jobs.", toolRefs: ["cron.add", "cron.update", "cron.list", "cron.remove"] }],
    toolPrefixes: ["cron.", "job.", "scheduler.", "taskflow."],
  },
  network: {
    title: "Network", path: "/network",
    description: "View paired devices, saved servers and recent network checks.",
    examples: ["Show my network", "Assess an authorized host", "Inspect connected nodes"],
    features: [
      { id: "discovery", description: "See known machines and their permissions without contacting them. Past SSH logins don’t confirm access today.",
        examples: [
          "Which of my machines can you access over SSH?", "Show my computers and servers", "My devices and laptops",
          "Show my connected computers, hosts and PCs", "My PC and laptop", "Which devices are on my network?",
          "Known hosts and computers on my network", "My home server and NAS",
          "Which hosts are online?", "Reachable PCs on Tailscale", "Wake-on-LAN on all my devices", "Enable WoL",
          "Welche meiner Maschinen sind erreichbar?", "Welche Rechner kannst du erreichen?", "Meine Server und Geräte im Netzwerk",
          "Mit welchen Geräten bist du verbunden?",
          "Auf welche Computer hast du Zugriff?", "Geräte aufwecken", "Inspect connected nodes",
        ],
        toolRefs: ["network.machines"] },
      { id: "agent-machines", description: "Set up approved agent work on the gateway, SSH hosts and paired nodes under Network → Machines. Check capacity, run a task or review one command.",
        examples: ["Manage agent machines", "Run a build on an available worker", "Remember a machine administrator password", "Use an SSH host for tests"],
        toolRefs: ["machine.list", "machine.doctor", "machine.run", "machine.exec"] },
      { id: "paired_desktops", description: "See connected paired desktops and their terminal permissions.",
        examples: ["List paired desktops", "Paired desktop targets"], toolRefs: ["computer.targets"] },
      { id: "scan", examples: ["Scan the network", "Assess an authorized host"], description: "Run an authorized network scan with an explicit scope.", toolRefs: ["network.scan"] },
      { id: "assessment", description: "Use registered security tools with their scope and consent requirements.", toolRefs: ["security.scope.get", "security.results.show"] }],
    toolPrefixes: ["network.", "security.", "node.", "ssh.", "machine."],
  },
  settings: {
    queryParameters: {
      q: "Search settings across tabs; overrides saved search, including q= to clear.",
      tab: "Settings tab: general, voice, api, browser, tools, extensions, skills, email, channels, nodes, shortcuts, usage, activity, changelog.",
      toolsQ: "Filter tools; use tab=tools.",
      extensionsQ: "Filter extensions; use tab=extensions.",
      skillsQ: "Filter installed skills; use tab=skills&skillsTab=installed.",
      marketplaceQ: "Search ClawHub; use tab=skills&skillsTab=marketplace.",
      skillsTab: "Skills subtab: installed, marketplace, or proposals.",
    },
    title: "Settings", path: "/settings",
    description: "Configure Jait, providers, models, tool policies, skills, plugins, channels, and gateway services.",
    examples: ["Configure Jait", "Show tools", "Connect a provider", "Manage skills"],
    features: [
      { id: "account", description: "Read and update account preferences, provider defaults, default chat access, tool availability, and API, voice, or meeting options.",
        examples: ["Renew my expired speaker session", "Reconnect my local voice bridge", "Speaker sign-in renewal", "Sprachbox erneut anmelden"],
        toolRefs: ["settings.get", "settings.update"] },
      { id: "installed-skills", href: "/settings?tab=skills&skillsTab=installed", description: "Find installed skills and read their instructions.",
        examples: ["Find installed skills", "Search skills by name", "Read a skill", "Installierte Skills finden"],
        toolRefs: ["skills.search", "skills.read"] },
      { id: "browser_profiles", href: "/settings?tab=browser", description: "Configure persistent Chromium profiles, Chrome extensions and Bitwarden for agents and Teams. Use private setup for secrets or approve agent assistance in chat.", toolRefs: ["browser.profiles"] },
      { id: "discovery", description: "Inspect available tools and the live product capability catalog.", toolRefs: ["jait.catalog", "tools.search", "tools.list"] },
    ],
    toolPrefixes: ["gateway.", "provider.", "model.", "tools.", "skill.", "skills.", "plugin.", "channels.", "os.", "decision.", "jait.catalog"],
  },
} as const satisfies Record<string, JaitPageContract>;

export type JaitPageId = keyof typeof JAIT_PAGES;
/** Integration pages remain routable so setup, saved links, and recovery work. */
export function isJaitPageInNavigation(
  pageId: JaitPageId,
  connected: Partial<Record<JaitIntegration, boolean>>,
): boolean {
  // Messenger hosts Matrix sign-in, so it must stay reachable before a session exists.
  if (pageId === "messenger") return true;
  const page: JaitPageContract = JAIT_PAGES[pageId];
  return !page.integration || connected[page.integration] === true;
}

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
