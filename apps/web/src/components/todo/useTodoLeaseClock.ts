import { useEffect, useState } from 'react'
import type { JaitTodo } from '@/lib/agents-api'

export function todoLeaseActive(todo: JaitTodo, now = Date.now()) {
  return Boolean(todo.work?.leaseExpiresAt && Date.parse(todo.work.leaseExpiresAt) > now)
}

export function useTodoLeaseClock(todos: readonly JaitTodo[]) {
  const [now, setNow] = useState(Date.now)
  const nextExpiry = todos.reduce((next, todo) => {
    const expiresAt = Date.parse(todo.work?.leaseExpiresAt ?? '')
    return expiresAt > now ? Math.min(next, expiresAt) : next
  }, Infinity)

  useEffect(() => {
    if (!Number.isFinite(nextExpiry)) return
    const timer = window.setTimeout(() => setNow(Date.now()), Math.max(0, nextExpiry - Date.now()))
    return () => window.clearTimeout(timer)
  }, [nextExpiry, now])

  return Math.max(now, Date.now())
}
