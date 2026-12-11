interface BranchSession {
  id: string
  projectId: string | null
  metadata?: string | null
}

type SessionBranchRow<T> = { session: T; depth: number; hasChildren: boolean }

function readParentId(metadata: BranchSession['metadata']): string | undefined {
  if (!metadata) return undefined
  try {
    const parentId = JSON.parse(metadata)?.branch?.parentSessionId
    return typeof parentId === 'string' ? parentId : undefined
  } catch {
    return undefined
  }
}

function sidebarParentId(session: BranchSession, sessionsById: ReadonlyMap<string, BranchSession>): string | undefined {
  const parentId = readParentId(session.metadata)
  if (!parentId || parentId === session.id) return undefined
  return sessionsById.get(parentId)?.projectId === session.projectId ? parentId : undefined
}

/** Keep each parent and its visible descendants together when paging the sidebar. */
export function sessionSidebarBranches<T extends BranchSession>(
  sessions: readonly T[],
  limit = Infinity,
  manualOrder?: readonly string[],
  collapsedParents?: ReadonlySet<string>,
  getPriority?: (session: T) => { rank: number; time: string } | null,
): { rows: SessionBranchRow<T>[]; hasOlder: boolean } {
  const indices = new Map(sessions.map((session, index) => [session.id, index]))
  const sessionsById = new Map(sessions.map((session) => [session.id, session]))
  const arranged = new Set(manualOrder)
  const children = new Map<string, T[]>()
  const roots: T[] = []
  for (const session of sessions) {
    const parentId = sidebarParentId(session, sessionsById)
    if (!parentId) {
      roots.push(session)
      continue
    }
    const siblings = children.get(parentId) ?? []
    siblings.push(session)
    children.set(parentId, siblings)
  }

  const seen = new Set<string>()
  const groups: Array<{ rows: SessionBranchRow<T>[]; rank: number; priority: number; priorityTime: number }> = []
  // The second pass also keeps rows reachable if older or malformed metadata forms a cycle.
  for (const root of [...roots, ...sessions]) {
    if (seen.has(root.id)) continue
    const rows: Array<Omit<SessionBranchRow<T>, 'hasChildren'>> = []
    let rank = indices.get(root.id)!
    let priority = 0
    let priorityTime = 0
    const pending: typeof rows = [{ session: root, depth: 0 }]
    while (pending.length) {
      const row = pending.pop()!
      if (seen.has(row.session.id)) continue
      seen.add(row.session.id)
      rows.push(row)
      const rowPriority = getPriority?.(row.session)
      if (rowPriority && rowPriority.rank >= priority) {
        const time = Date.parse(rowPriority.time) || 0
        priorityTime = rowPriority.rank > priority ? time : Math.max(priorityTime, time)
        priority = rowPriority.rank
      }
      // Recent forks can bring an older parent into view. Reordering an existing
      // child only changes its place among siblings.
      if (!arranged.has(row.session.id)) rank = Math.min(rank, indices.get(row.session.id)!)
      const descendants = children.get(row.session.id) ?? []
      for (let index = descendants.length - 1; index >= 0; index--) {
        pending.push({ session: descendants[index]!, depth: row.depth + 1 })
      }
    }
    const visibleRows: SessionBranchRow<T>[] = []
    let collapsedDepth = Infinity
    for (const [index, row] of rows.entries()) {
      if (row.depth > collapsedDepth) continue
      const hasChildren = (rows[index + 1]?.depth ?? 0) > row.depth
      visibleRows.push({ ...row, hasChildren })
      collapsedDepth = hasChildren && collapsedParents?.has(row.session.id) ? row.depth : Infinity
    }
    groups.push({ rows: visibleRows, rank, priority, priorityTime })
  }

  groups.sort((a, b) => b.priority - a.priority || b.priorityTime - a.priorityTime || a.rank - b.rank)
  return {
    rows: groups.slice(0, limit).flatMap((group) => group.rows),
    hasOlder: groups.length > limit,
  }
}
