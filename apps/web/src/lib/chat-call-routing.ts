import type { ChatMessage } from '@/hooks/useChat'
import type { TeamRoomSnapshot } from './team-chat-api'

export interface CallAgent {
  id: string
  name: string
  avatar: string
  paused?: boolean
}

export interface SpokenTurn {
  text: string
  clientMessageId: string
  signal: AbortSignal
  /** A draft may follow only the session created by this turn. */
  onCreated: (id: string) => void
}

export interface ChatCallSource {
  kind: 'chat' | 'thread'
  sessionId: string | null
  projectId?: string | null
  agent?: CallAgent
  messages: readonly ChatMessage[]
  busy: boolean
  loading?: boolean
  send: (turn: SpokenTurn) => Promise<'sent' | 'retry' | 'aborted' | 'queued'>
}

export interface TeamCallSource {
  kind: 'team'
  snapshot: TeamRoomSnapshot
  send: (turn: SpokenTurn, recipientIds: string[]) => Promise<string>
}

export type CallSource = ChatCallSource | TeamCallSource

export function callMembers(source: CallSource): CallAgent[] {
  return source.kind === 'team'
    ? source.snapshot.members.filter(member => !member.paused)
    : source.agent ? [source.agent] : []
}

export function sameConversation(previous: CallSource, next: CallSource, createdId?: string) {
  if (previous.kind === 'team' || next.kind === 'team') {
    return previous.kind === 'team' && next.kind === 'team' && previous.snapshot.room.id === next.snapshot.room.id
  }
  return previous.kind === next.kind && previous.agent?.id === next.agent?.id && !next.agent?.paused
    && previous.projectId === next.projectId
    && (previous.sessionId === next.sessionId || (!previous.sessionId && createdId === next.sessionId))
}

const words = (value: string): string[] => value.normalize('NFKC').toLowerCase().match(/[\p{L}\p{M}\p{N}]+/gu) ?? []

/** Match a spoken address, not every name in the question ("Ada, how is Jo doing?"). */
export function teamCallRecipients(text: string, members: readonly CallAgent[]): string[] {
  const names = members.map(member => ({ member, parts: words(member.name) }))
    .filter(({ parts }) => parts.length).sort((a, b) => b.parts.length - a.parts.length)
  const findName = (input: string[]) => {
    const full = names.filter(({ parts }) => parts.every((part, i) => part === input[i]))
    const matches = full.length ? full.filter(item => item.parts.length === full[0].parts.length)
      : names.filter(item => item.parts[0] === input[0])
    if (matches.length > 1) throw new Error('More than one agent has that name. Say the full name.')
    const match = matches[0]
    if (match?.member.paused) throw new Error(match.member.name + ' is paused. Try another name.')
    return match && { id: match.member.id, length: full.length ? match.parts.length : 1 }
  }
  const input = words(text)
  if (['hey', 'hi', 'hello', 'hallo', 'okay'].includes(input[0])) input.shift()
  const ids = new Set<string>()
  while (input.length) {
    const name = findName(input)
    if (!name) break
    ids.add(name.id)
    input.splice(0, name.length)
    if (['and', 'und'].includes(input[0])) input.shift()
  }
  // Also recognize "What are you working on, Alex?".
  if (!ids.size && text.includes(',')) {
    const suffix = words(text.slice(text.lastIndexOf(',') + 1))
    const name = findName(suffix)
    if (name?.length === suffix.length) ids.add(name.id)
  }
  const recipients = ids.size ? [...ids] : members.filter(member => !member.paused).map(member => member.id)
  if (!recipients.length) throw new Error('There are no active agents to call.')
  if (recipients.length > 10) throw new Error('Name up to ten agents for this turn.')
  return recipients
}

export interface PendingChatReply {
  text: string
  clientMessageId: string
  previousUsers?: Set<string>
}

/** Wait for the settled row following our own prompt. A later turn cannot answer an earlier one. */
export function completedChatReply(source: ChatCallSource, pending: PendingChatReply) {
  if (source.busy || source.loading) return
  const index = source.messages.findIndex(message => {
    if (message.role !== 'user' || message.kind === 'system-notice') return false
    // Older Agents page thread activities have no chat client ID.
    if (source.kind === 'thread') return !pending.previousUsers?.has(message.id)
      && (message.displayContent ?? message.content).trim() === pending.text
    return [message.id, message.clientMessageId, message.renderId].includes(pending.clientMessageId)
  })
  if (index < 0) return
  let reply: ChatMessage | undefined
  for (const message of source.messages.slice(index + 1)) {
    if (message.role === 'user') break
    if (message.persona && message.persona.id !== source.agent?.id) continue
    if (message.content.trim()) reply = message
  }
  const segments = reply?.segments
  if (segments?.some(segment => segment.type === 'error')) throw new Error('The turn failed. Check the conversation.')
  // During a long task, progress messages can otherwise use up the entire
  // spoken excerpt before the actual answer is reached.
  const lastTool = segments?.findLastIndex(segment => segment.type === 'toolGroup') ?? -1
  if (segments && lastTool >= 0) {
    const final = segments.slice(lastTool + 1)
      .flatMap(segment => segment.type === 'text' ? [segment.content] : []).join(' ').trim()
    if (final) return final
  }
  return reply?.content.trim()
}

export interface SpokenReply { text: string; agent?: CallAgent }

export interface PendingTeamReply {
  messageId: string
  recipients: Set<string>
  seen: Set<string>
}

/** A room refresh may include old history, unrelated work and several replies at once. */
export function takeTeamReplies(snapshot: TeamRoomSnapshot, pending: PendingTeamReply): SpokenReply[] {
  const replies: SpokenReply[] = []
  for (const message of snapshot.messages) {
    if (message.roomId !== snapshot.room.id || message.parentMessageId !== pending.messageId
      || message.sender.kind !== 'agent' || !pending.recipients.has(message.sender.id)
      || pending.seen.has(message.id) || !message.content.trim()
      || message.coordinationEvent?.kind === 'goal-follow-up'
      || (message.recipientIds.length && ['assignment', 'review', 'question'].includes(message.kind))) continue
    const agent = snapshot.members.find(member => member.id === message.sender.id && !member.paused)
    if (!agent) continue
    pending.seen.add(message.id)
    replies.push({ text: message.content, agent })
  }
  return replies
}
