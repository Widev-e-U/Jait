import { createContext, useContext, type RefObject } from 'react'
import { safeNotificationLink } from '@jait/shared'
import { parseAppView, type AppView } from '@/lib/app-view'

// Pages rendered beside chat use local view state. Opening them must not restore a deep
// link, consume a draft, persist a preference or mark a conversation read.
export const GuidedPage = createContext(false)
export const useGuidedPage = () => useContext(GuidedPage)

// Keep the names stable and explanations independent of message text, account names and
// field values. Adding a catalog page requires an explicit set of targets here.
export const GUIDE_LABELS = {
  chat: { composer: 'Write a message', attach: 'Attach a file', call: 'Call this chat', voice: 'Dictate a message' },
  messenger: {
    homeserver: 'Enter the Matrix homeserver URL', search: 'Search conversations and messages',
    connections: 'Manage connections', all: 'Show all conversations', unread: 'Find unread conversations',
    filters: 'Filter the conversation list',
  },
  agents: {
    graph: 'See reporting lines', list: 'Browse the agent list', 'new-agent': 'Create an agent',
    'self-checks': 'Run agent self-checks',
  },
  threads: { list: 'Browse execution threads', refresh: 'Refresh threads', more: 'Show more threads', fewer: 'Show fewer threads' },
  pulls: {
    setup: 'Connect a GitHub repository', repository: 'Choose a repository',
    open: 'Open pull requests', closed: 'Closed pull requests', merged: 'Merged pull requests', all: 'All pull requests',
  },
  todo: {
    list: 'View tasks as a list', board: 'Group tasks by status', calendar: 'See tasks by date',
    repository: 'Choose a repository', search: 'Search tasks', history: 'Review completed tasks',
  },
  email: {
    setup: 'Connect an email account', account: 'Choose a mailbox', folders: 'Browse mail folders',
    search: 'Search mail', compose: 'Write an email', settings: 'Open email settings',
  },
  calendar: {
    source: 'Choose a calendar', list: 'See upcoming events', month: 'See the month',
    previous: 'Previous month', next: 'Next month', today: 'Return to today', refresh: 'Refresh events',
  },
  memory: {
    memories: 'Browse saved memories', meetings: 'Find meeting notes', projects: 'Review project and chat context',
    threads: 'Review thread context', search: 'Search memories', add: 'Add a memory',
  },
  jobs: { 'new-job': 'Create a scheduled job', refresh: 'Refresh jobs', previous: 'Previous jobs', next: 'Next jobs' },
  network: { machines: 'Open agent machines', enroll: 'Set up a machine for a project', 'machine-policy': 'Review machine access and limits', 'machine-health': 'Check the selected machine', nodes: 'Toggle Jait nodes', resource: 'Inspect a resource', refresh: 'Refresh the network', checks: 'View security checks' },
  settings: {
    search: 'Search settings', general: 'General preferences', voice: 'Configure voice',
    api: 'Manage providers and API access', browser: 'Browser preferences', tools: 'Manage tools',
    extensions: 'Manage extensions', skills: 'Manage skills', email: 'Mail and calendar accounts',
    channels: 'Manage channels', nodes: 'Manage connected nodes', shortcuts: 'Find keyboard shortcuts',
    usage: 'Review usage', activity: 'Review activity', changelog: 'See what changed',
  },
} satisfies Record<AppView, Record<string, string>>

// Only user-clicked page and tab links are local to the guide. Never drop a
// record ID, search, or other destination parameter by opening a generic page.
export function guideLinkDestination(href: string): { page: AppView; tab?: string } | null {
  const internal = safeNotificationLink(href)
  if (!internal) return null
  const { pathname, searchParams: params } = new URL(internal, 'https://jait.invalid')
  const page = pathname === '/' ? 'chat' : parseAppView(pathname.slice(1))
  if (!page) return null
  if (!params.size) return { page }
  const tab = params.get('tab')
  if (page !== 'settings' || params.size !== 1 || !tab || tab === 'search' || !Object.hasOwn(GUIDE_LABELS.settings, tab)) return null
  return { page, tab }
}

export const GuideLinks = createContext<{
  settingsTab?: string
  open: (link: string) => boolean
} | null>(null)
export const useGuideLinks = () => useContext(GuideLinks)

type TargetId<P extends AppView> = keyof typeof GUIDE_LABELS[P] & string
type Registration = { page: AppView; id: string; label: string; activate?: () => void }
export type GuideTarget = Registration & { element: HTMLElement }

// A data attribute alone is never authority. Only React-owned elements registered by
// the page can be discovered. No selectors, text scraping or synthetic clicks from MCP.
const registered = new WeakMap<HTMLElement, Registration>()

function register<P extends AppView, E extends HTMLElement = HTMLElement>(
  page: P, id: TargetId<P>, options: { activate?: () => void; ref?: RefObject<E | null> } = {},
) {
  const { activate, ref } = options
  const labels: Record<string, string> = GUIDE_LABELS[page]
  const label = labels[id]
  return {
    'data-guide': id,
    ref: (element: E | null) => {
      if (!element) return
      registered.set(element, { page, id, label, activate })
      if (ref) ref.current = element
      return () => {
        registered.delete(element)
        if (ref?.current === element) ref.current = null
      }
    },
  }
}

export function guideTarget<P extends AppView, E extends HTMLElement = HTMLElement>(
  page: P, id: TargetId<P>, { ref }: { ref?: RefObject<E | null> } = {},
) {
  return register(page, id, { ref })
}

// Only local navigation belongs here. Editing, submit and approval controls stay user-owned.
export function guideButton<P extends AppView>(page: P, id: TargetId<P>, onClick: () => void) {
  return { ...register(page, id, { activate: onClick }), onClick }
}

export function guideTab<P extends 'settings' | 'memory'>(page: P, value: TargetId<P>, select: (id: string) => void) {
  return { ...register(page, value, { activate: () => select(value) }), value }
}

export function guideControls(root: HTMLElement | null, page: AppView) {
  const unique = new Map<string, GuideTarget | null>()
  for (const element of root?.querySelectorAll<HTMLElement>('[data-guide]') ?? []) {
    const entry = registered.get(element)
    if (!entry || entry.page !== page || entry.id !== element.dataset.guide) continue
    if (element.closest('[hidden], [inert], [aria-hidden=true], [aria-disabled=true]') ||
        element.matches(':disabled, input[type=password], input[type=hidden]') ||
        !element.getClientRects().length || element.checkVisibility?.({ opacityProperty: true, visibilityProperty: true }) === false) continue
    unique.set(entry.id, unique.has(entry.id) ? null : { ...entry, element })
  }
  return [...unique.values()].filter((item): item is GuideTarget => item !== null)
}
