import type { ReactElement } from 'react'
import { notificationContextHasAgentIdentity, safeNotificationLink, type NotificationContext } from '@jait/shared'
import { AgentAvatar } from '@/components/manager/agent-avatar'
import { normalizePersonaAvatar } from '@/lib/persona-agents'
import { openNotification } from './notification-navigation'
import './agent-notification-toast.css'

/** In-app toast using the same avatar as the agent's profile. */
export interface AgentIdentityToastNotification extends NotificationContext {
  id: string
  title: string
  body: string
  onOpen?: () => void
  actionLabel?: string
  level?: 'info' | 'success' | 'warning' | 'error'
}

/** True when the payload names an agent, using the shared sanitizing predicate. */
export function agentIdentityToastEnabled(notif: NotificationContext | null | undefined): boolean {
  return notificationContextHasAgentIdentity(notif)
}

/** First grapheme of the agent name, for the avatar-less fallback badge. */
function agentInitial(name: string): string {
  const trimmed = name.trim()
  // Spread iterates code points, so an emoji or accented label yields one glyph.
  return trimmed ? (Array.from(trimmed)[0] ?? '') : ''
}

export function buildAgentIdentityToast(notif: AgentIdentityToastNotification): ReactElement {
  const name = notif.agentName?.trim() ?? ''
  const senderIsTitle = Boolean(name && notif.title === name)
  const senderPrefix = `${name} · `
  const title = name && notif.title.startsWith(senderPrefix) ? notif.title.slice(senderPrefix.length) : notif.title
  const role = senderIsTitle ? '' : (notif.agentRole?.trim() ?? '')
  const avatar = notif.agentAvatar?.trim() ?? ''
  const initial = agentInitial(name || role)
  // The same sanitizer the OS activation path uses: an unsafe or unknown target
  // never renders an inert or dangerous action.
  const link = safeNotificationLink(notif.link)
  const id = notif.replaceId ?? notif.id

  return (
    <div
      className="agent-identity-toast"
      data-notification-id={notif.id}
      data-level={notif.level ?? 'info'}
      data-agent-avatar={avatar ? normalizePersonaAvatar(avatar) : ''}
    >
      <div className="agent-identity-toast-avatar">
        {avatar
          ? <AgentAvatar avatar={avatar} className="h-9 w-9" />
          : <span className="agent-identity-toast-initial" aria-hidden="true">{initial}</span>}
      </div>
      <div className="agent-identity-toast-content">
        {name ? <div className="agent-identity-toast-name">{name}</div> : null}
        {role ? <div className="agent-identity-toast-role">{role}</div> : null}
        {!senderIsTitle ? <div className="agent-identity-toast-title">{title}</div> : null}
        {notif.body ? <div className="agent-identity-toast-body">{notif.body}</div> : null}
      </div>
      {link ? (
        <button
          type="button"
          className="agent-identity-toast-action"
          onClick={notif.onOpen ?? (() => openNotification({ id, link }))}
        >
          {notif.actionLabel ?? 'Open'}
        </button>
      ) : null}
    </div>
  )
}
