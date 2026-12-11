export const SIDEBAR_ORDER_KEY = 'jait.sidebar.manualOrder.v1'

export type SidebarOrder = Record<string, string[]>

export function orderSidebarItems<T extends { id: string }>(items: T[], order?: string[]): T[] {
  if (!order?.length) return items
  const ranks = new Map(order.map((id, index) => [id, index]))
  return [...items].sort((a, b) => (ranks.get(a.id) ?? -1) - (ranks.get(b.id) ?? -1))
}

/**
 * `orderSidebarItems` for the project list, which the server pages newest
 * first. Projects missing from the saved order sort first there so a project
 * created after the user arranged the list lands on top. But the ones that come
 * after every arranged project are older, not new: they were just paged in by
 * "Show more projects" (a saved order only covers the projects loaded when it
 * was made). They stay below the user's order, in the server's order, instead
 * of jumping above it.
 */
export function orderSidebarProjects<T extends { id: string }>(projects: T[], order?: string[]): T[] {
  if (!order?.length) return projects
  const arranged = new Set(order)
  let olderStart = projects.length
  while (olderStart > 0 && !arranged.has(projects[olderStart - 1]!.id)) olderStart--
  return [...orderSidebarItems(projects.slice(0, olderStart), order), ...projects.slice(olderStart)]
}

export function moveSidebarItem(ids: string[], source: string, target: string, after: boolean): string[] {
  if (source === target || !ids.includes(source) || !ids.includes(target)) return ids
  const next = ids.filter((id) => id !== source)
  next.splice(next.indexOf(target) + (after ? 1 : 0), 0, source)
  return next
}

export function readSidebarOrder(): SidebarOrder {
  if (typeof window === 'undefined') return {}
  try {
    const value: unknown = JSON.parse(window.localStorage.getItem(SIDEBAR_ORDER_KEY) || '{}')
    if (!value || typeof value !== 'object' || Array.isArray(value)) return {}
    return Object.fromEntries(Object.entries(value).filter(([, ids]) => Array.isArray(ids) && ids.every((id) => typeof id === 'string')))
  } catch { return {} }
}

export function writeSidebarOrder(order: SidebarOrder): void {
  if (typeof window === 'undefined') return
  try { window.localStorage.setItem(SIDEBAR_ORDER_KEY, JSON.stringify(order)) } catch { /* storage unavailable */ }
}
