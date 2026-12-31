import { parseJaitRenderedLink, type JaitRenderedLink } from '@jait/shared'
import { ExternalLink } from 'lucide-react'
import { openNotification } from '@/lib/notification-navigation'
import { unwrapCatalogData } from './catalog-tool-result'

type LinkProps = { data: unknown; openBesideChat?: (href: string) => boolean }

export function JaitLinkResult({ data, openBesideChat }: LinkProps) {
  const link = parseJaitRenderedLink(unwrapCatalogData(data))
  if (!link) return <p className="text-xs text-muted-foreground">Link unavailable</p>
  return renderDestinationLink(link, openBesideChat)
}

function renderDestinationLink(link: JaitRenderedLink, openBesideChat: LinkProps['openBesideChat'], key?: string) {
  return <a key={key} href={link.href} data-testid="jait-link-result"
    className="inline-flex items-center gap-2 rounded-md border bg-background/70 px-3 py-2 text-sm text-primary hover:underline"
    onClick={(event) => {
      if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
      event.preventDefault()
      event.stopPropagation()
      if (!openBesideChat?.(link.href)) openNotification({ id: `jait-link:${link.href}`, link: link.href })
    }}><ExternalLink className="h-3.5 w-3.5" />{link.label}</a>
}

export function ToolDestinationLinks({ data, openBesideChat }: LinkProps) {
  const { destinationLinks } = unwrapCatalogData(data)
  if (!Array.isArray(destinationLinks)) return null
  const links = destinationLinks.slice(0, 10).flatMap(value => {
    const link = parseJaitRenderedLink(value)
    return link ? [link] : []
  })
  return links.length ? <div className="ml-8 mr-3 mb-2 flex flex-wrap gap-2">
    {links.map((link, index) => renderDestinationLink(link, openBesideChat, `${link.href}:${index}`))}
  </div> : null
}
