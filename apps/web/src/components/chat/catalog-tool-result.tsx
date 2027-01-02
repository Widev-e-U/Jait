import { JAIT_INTEGRATION_SETUP, JAIT_PAGES, JAIT_PAGE_IDS, listJaitDestinations, type JaitPageContract, type JaitPageId } from '@jait/shared'
import { Button } from '@/components/ui/button'
import { openNotification } from '@/lib/notification-navigation'
import { useGuideLinks } from '@/components/app-shell/guide-targets'

/** External providers may preserve the MCP text envelope rather than raw data. */
export function unwrapCatalogData(value: unknown, depth = 0): Record<string, unknown> {
  if (depth > 6 || value == null) return {}
  if (typeof value === 'string') {
    const start = value.indexOf('{')
    try { return start >= 0 ? unwrapCatalogData(JSON.parse(value.slice(start)), depth + 1) : {} } catch { return {} }
  }
  if (Array.isArray(value)) {
    for (const child of value.slice(0, 30)) {
      const result = unwrapCatalogData(child, depth + 1)
      if (Object.keys(result).length) return result
    }
    return {}
  }
  if (typeof value !== 'object') return {}
  const record = value as Record<string, unknown>
  if (Array.isArray(record.pages) || Array.isArray(record.pageLinks) || Array.isArray(record.destinationLinks) || record.kind === 'jait-link' || record.kind === 'mermaid-diagram') return record
  for (const key of ['data', 'result', 'structuredContent', 'content', 'text']) {
    const result = unwrapCatalogData(record[key], depth + 1)
    if (Object.keys(result).length) return result
  }
  return {}
}

export function CatalogToolResult({ data }: { data: unknown }) {
  const guide = useGuideLinks()
  const record = unwrapCatalogData(data)
  const pages = Array.isArray(record.pages) ? record.pages : []
  type Group = {
    id: string
    label: string
    items: { id: string; description: string; notice?: string; unknown: boolean }[]
  }
  const groups = new Map<string, Group>()
  for (const entry of Array.isArray(record.recommendations) ? record.recommendations : []) {
    if (!entry || !JAIT_PAGE_IDS.includes(entry.pageId)) continue
    const page: JaitPageContract = JAIT_PAGES[entry.pageId as JaitPageId]
    const feature = page.features.find(feature => feature.id === entry.featureId)
    if (!feature) continue
    const integration = feature.integration ?? page.integration
    const setup = integration && entry.availability === 'needs-setup' ? JAIT_INTEGRATION_SETUP[integration] : undefined
    const href = setup?.href ?? feature.href ?? page.path
    const label = setup?.label ?? (feature.id === 'team_chat' ? 'Open Team Chats'
      : feature.id === 'meeting_recording' ? 'Open meeting settings' : `Open ${page.title}`)
    const notice = setup ? undefined
      : entry.toolAvailability === 'unavailable' ? 'This action is unavailable in this chat.'
      : entry.availability === 'restricted' ? 'Assistant access is restricted.'
      : entry.toolAvailability === 'partial' ? 'Only some actions are available in this chat.'
      : undefined
    const id = `${entry.pageId}:${feature.id}`
    const group: Group = groups.get(href) ?? { id: feature.id, label, items: [] }
    if (!group.items.some(item => item.id === id)) {
      group.items.push({ id, description: feature.description, notice, unknown: entry.availability === 'unknown' })
      groups.set(href, group)
    }
  }
  return <div className="space-y-3" data-testid="jait-catalog-result">
    {Array.from(groups, ([href, group]) => (
      <section key={href} className="space-y-3 rounded-lg border p-3">
        {group.items.map(item => <div key={item.id} className="space-y-1">
          <p className="text-pretty text-sm">{item.description}</p>
          {item.notice && <p className="text-pretty text-xs text-muted-foreground">{item.notice}</p>}
          {item.unknown && <p className="text-xs text-muted-foreground">Connection status is unavailable.</p>}
        </div>)}
        <Button type="button" size="panel" variant="outline" onClick={() => {
          if (!guide?.open(href)) openNotification({ id: `catalog:${group.id}`, link: href })
        }}>
          {group.label}
        </Button>
      </section>
    ))}
    {pages.map((entry) => {
      if (!entry || typeof entry !== 'object') return null
      const page = entry as { id?: string; features?: Array<{ id: string; description: string; missingToolRefs?: string[] }>; tools?: Array<{ name: string }>; toolCount?: number; hasMoreTools?: boolean }
      if (!page.id || !JAIT_PAGE_IDS.includes(page.id as JaitPageId)) return null
      const definition = JAIT_PAGES[page.id as JaitPageId]
      return <section key={page.id} className="rounded-md border p-3">
        <h3 className="text-sm font-medium">{definition.title}</h3>
        <p className="mt-1 text-xs text-muted-foreground">{definition.description}</p>
        {Array.isArray(page.features) && page.features.map((feature) => <div key={feature.id} className="mt-2 text-xs">
          <p>{feature.description}</p>
          {!!feature.missingToolRefs?.length && <p className="mt-1 text-muted-foreground">Tools unavailable: {feature.missingToolRefs.join(', ')}</p>}
        </div>)}
        {Array.isArray((entry as { destinations?: unknown }).destinations) && <details className="mt-2 text-xs">
          <summary className="cursor-pointer">Direct links</summary>
          <ul className="mt-1 list-disc space-y-1 pl-4">{listJaitDestinations(page.id as JaitPageId).map(destination => <li key={destination.id}>
            {destination.title} <code>{destination.id}</code>{Object.keys(destination.parameters).length > 0 && ` (${Object.keys(destination.parameters).join(', ')})`}
          </li>)}</ul>
        </details>}
        {page.hasMoreTools && <p className="mt-2 text-xs text-muted-foreground">Showing {page.tools?.length ?? 0} of {page.toolCount} tools. Ask Jait for more tools on this page.</p>}
        {Array.isArray(page.tools) && page.tools.length > 0 && <p className="mt-2 break-words text-xs text-muted-foreground">Tools: {page.tools.map((tool) => tool.name).join(', ')}</p>}
      </section>
    })}
  </div>
}
