import { useSyncExternalStore } from 'react'
import { getApiUrl } from './gateway-url'

interface MeetingSpeakers {
  self: string
  participants: string[]
}

const empty: MeetingSpeakers = { self: '', participants: [] }
const changeEvent = 'jait:meeting-speakers'

function storageKey(userId: string) {
  return `jait:meeting-speakers:${getApiUrl()}:${userId}`
}

function cleanName(value: unknown): string {
  return typeof value === 'string' ? value.trim().slice(0, 80) : ''
}

export function mergeSpeakerNames(names: readonly string[], self: string) {
  const unique = new Map<string, string>()
  for (const value of names) {
    const name = cleanName(value)
    const key = name.toLowerCase()
    if (name && key !== self.toLowerCase() && !unique.has(key)) unique.set(key, name)
  }
  return [...unique.values()]
}

function parse(raw: string | null): MeetingSpeakers {
  if (!raw) return empty
  try {
    const saved = JSON.parse(raw)
    const self = cleanName(saved.self)
    return { self, participants: Array.isArray(saved.participants) ? mergeSpeakerNames(saved.participants, self) : [] }
  } catch {
    return empty
  }
}

function subscribe(onChange: () => void) {
  window.addEventListener(changeEvent, onChange)
  window.addEventListener('storage', onChange)
  return () => {
    window.removeEventListener(changeEvent, onChange)
    window.removeEventListener('storage', onChange)
  }
}

export function updateMeetingSpeakers(userId: string, update: (current: MeetingSpeakers) => MeetingSpeakers) {
  const key = storageKey(userId)
  const next = update(parse(window.localStorage.getItem(key)))
  const self = cleanName(next.self)
  const participants = mergeSpeakerNames(next.participants, self)
  if (self || participants.length) window.localStorage.setItem(key, JSON.stringify({ self, participants }))
  else window.localStorage.removeItem(key)
  window.dispatchEvent(new Event(changeEvent))
}

export function useMeetingSpeakers(userId?: string) {
  const raw = useSyncExternalStore(subscribe, () => {
    try {
      return userId ? window.localStorage.getItem(storageKey(userId)) : null
    } catch {
      return null
    }
  }, () => null)
  return parse(raw)
}
