import type { MessengerMentionMember, MessengerMentionPart } from '@jait/shared'

export function mentionChoices(members: MessengerMentionMember[]) {
  const choices = members.map(member => ({ ...member, label: member.name.trim().replace(/^@/, '') }))
  const counts = new Map<string, number>()
  for (const { label } of choices) counts.set(label.toLowerCase(), (counts.get(label.toLowerCase()) ?? 0) + 1)
  return choices.map(member => ({
    ...member,
    label: member.label && counts.get(member.label.toLowerCase()) === 1 && !/[\r\n]/.test(member.label)
      ? member.label : member.userId.slice(1),
  }))
}

export function splitMentions(text: string, members: MessengerMentionMember[]): MessengerMentionPart[] | undefined {
  if (!members.length || !text.includes('@')) return
  const choices = mentionChoices(members).sort((a, b) => b.label.length - a.label.length)
  const parts: MessengerMentionPart[] = []
  let cursor = 0
  let mentions = 0
  for (const match of text.matchAll(/(?:^|[\s([{,])@/g)) {
    const start = match.index + match[0].length - 1
    if (start < cursor || mentions >= 50) continue
    const member = choices.find(({ label }) => label && text.slice(start + 1, start + 1 + label.length).toLowerCase() === label.toLowerCase()
      && !/^(?:[\p{L}\p{N}_@]|[.:-][\p{L}\p{N}])/u.test(text.slice(start + 1 + label.length)))
    if (!member) continue
    const end = start + 1 + member.label.length
    if (cursor < start) parts.push({ text: text.slice(cursor, start) })
    parts.push({ text: text.slice(start, end), userId: member.userId })
    cursor = end
    mentions++
  }
  if (!mentions) return
  if (cursor < text.length) parts.push({ text: text.slice(cursor) })
  return parts
}

export function isMatrixUserLink(href?: string): boolean {
  if (!href?.startsWith('https://matrix.to/#/')) return false
  try {
    return /^@[^:/\s]+:[^/\s]+$/.test(decodeURIComponent(href.slice('https://matrix.to/#/'.length).split('?')[0]!))
  } catch {
    return false
  }
}
