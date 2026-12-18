import { AgentAvatar } from '@/components/manager/agent-avatar'

export function AgentNotificationAvatar({ avatar, name }: { avatar?: string; name?: string }) {
  if (avatar?.trim()) return <AgentAvatar avatar={avatar} className="h-9 w-9" />
  const initial = Array.from(name?.trim() ?? '')[0]
  return initial ? <span className="agent-identity-toast-initial" aria-hidden="true">{initial}</span> : null
}
