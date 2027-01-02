import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ChatMessage } from '@/hooks/useChat'
import type { ChatCallSource, SpokenTurn, TeamCallSource } from './chat-call-routing'
import type { TeamRoomSnapshot } from './team-chat-api'
import { ChatCall, type ChatCallView } from './chat-call'
import { openCallMicrophone, transcribeCallTurn } from './chat-call-audio'
import { deviceVoices, speakReply } from './chat-call-speech'

vi.mock('./chat-call-audio', () => ({ openCallMicrophone: vi.fn(), transcribeCallTurn: vi.fn() }))
vi.mock('./chat-call-speech', () => ({ deviceVoices: vi.fn(), speakReply: vi.fn() }))

const ada = { id: 'a', name: 'Ada', avatar: 'Pixel' }
const lin = { id: 'l', name: 'Lin', avatar: 'Nova' }
const members = [ada, lin]
const voices = new Map(['', 'a', 'l'].map(id => [id, { voice: { name: id } as SpeechSynthesisVoice, pitch: 1, rate: 1 }]))
const listen = vi.fn()
const send = vi.fn<ChatCallSource['send']>()
const source: ChatCallSource = { sessionId: 'desk', kind: 'chat', agent: ada, messages: [], send, busy: false }
let view: ChatCallView | null
let call: ChatCall
let hear: (audio: Blob) => void
const settle = async () => { await vi.advanceTimersByTimeAsync(0) }

async function connect(target: ChatCallSource | TeamCallSource = source) {
  call = new ChatCall('owner', target, 'sample', next => { view = next })
  await call.connect()
  expect(view?.detail).toBe('Listening')
}

beforeEach(() => {
  vi.useFakeTimers()
  vi.resetAllMocks()
  vi.mocked(openCallMicrophone).mockImplementation(async (_, callback) => { hear = callback; return { listen } })
  vi.mocked(deviceVoices).mockResolvedValue(voices)
  vi.mocked(transcribeCallTurn).mockResolvedValue('Update?')
  vi.mocked(speakReply).mockResolvedValue()
  send.mockResolvedValue('sent')
})
afterEach(() => {
  call?.disconnect()
  vi.useRealTimers()
})

describe('one chat per call', () => {
  it('does not post until the user speaks and waits for a finished, correlated answer', async () => {
    await connect()
    expect(send).not.toHaveBeenCalled()
    hear(new Blob())
    await settle()
    const { clientMessageId } = send.mock.calls[0][0]
    expect(listen).toHaveBeenLastCalledWith(false)
    expect(view?.status).toBe('thinking')
    const messages: ChatMessage[] = [
      { id: clientMessageId, role: 'user', content: 'Update?' },
      { id: 'reply', role: 'assistant', content: 'Ready.' },
    ]
    call.update({ ...source, messages, busy: true })
    expect(speakReply).not.toHaveBeenCalled()
    call.update({ ...source, messages })
    call.update({ ...source, messages })
    expect(view?.speaker?.id).toBe(ada.id)
    expect(speakReply).toHaveBeenCalledTimes(1)
    expect(speakReply).toHaveBeenCalledWith('Ready.', voices.get('a'), expect.anything(), expect.anything())
    await settle()
    expect(listen).toHaveBeenLastCalledWith(true)
    call.update({ ...source, messages })
    expect(speakReply).toHaveBeenCalledTimes(1)
  })

  it('follows a first-turn session without adopting another chat', async () => {
    send.mockImplementation(async (turn: SpokenTurn) => {
      turn.onCreated('own-session')
      call.update({ ...source, agent: undefined, sessionId: 'own-session' })
      return 'sent'
    })
    await connect({ ...source, sessionId: null, agent: undefined })
    hear(new Blob())
    await settle()
    expect(view?.status).toBe('thinking')
    call.update({ ...source, sessionId: 'other', agent: undefined })
    expect(view).toBeNull()
    expect(vi.mocked(openCallMicrophone).mock.calls[0][0].aborted).toBe(true)
  })

  it.each(['mute', 'hangup', 'switch'] as const)('discards late transcription on %s', async action => {
    const pending = Promise.withResolvers<string>()
    vi.mocked(transcribeCallTurn).mockReturnValueOnce(pending.promise)
    await connect()
    hear(new Blob())
    if (action === 'mute') view?.toggleMic()
    if (action === 'hangup') call.disconnect()
    if (action === 'switch') call.update({ ...source, sessionId: 'other' })
    pending.resolve('This must not be sent.')
    await settle()
    expect(send).not.toHaveBeenCalled()
    expect(vi.mocked(transcribeCallTurn).mock.calls[0][3].aborted).toBe(true)
    if (action === 'mute') {
      expect(view?.detail).toBe('Mic muted')
      view?.toggleMic()
      expect(listen).toHaveBeenLastCalledWith(true)
    } else expect(view).toBeNull()
  })

  it('allows slow work to finish, but releases an unanswered turn once the chat settles', async () => {
    await connect()
    hear(new Blob())
    await settle()
    call.update({ ...source, busy: true })
    await vi.advanceTimersByTimeAsync(65_000)
    expect(view?.status).toBe('thinking')
    call.update(source)
    expect(view?.status).toBe('error')
    expect(view?.detail).toContain('No spoken reply')
    expect(speakReply).not.toHaveBeenCalled()
  })

  it('retries the connection without repeating a failed send', async () => {
    send.mockResolvedValueOnce('retry')
    await connect()
    hear(new Blob())
    await settle()
    expect(view?.status).toBe('error')
    view?.reconnect()
    await settle()
    expect(openCallMicrophone).toHaveBeenCalledTimes(2)
    expect(view?.status).toBe('listening')
    expect(send).toHaveBeenCalledOnce()
  })
})

const post = vi.fn<TeamCallSource['send']>()
function room(messages: object[] = []): TeamCallSource {
  const snapshot = { room: { id: 'team', name: 'Design' }, members, messages, deliveries: [] } as unknown as TeamRoomSnapshot
  return { kind: 'team', snapshot, send: post }
}
const replies = members.map(person => ({
  id: person.id, parentMessageId: 'question', roomId: 'team', sender: { ...person, kind: 'agent' },
  recipientIds: [], kind: 'result', content: person.name + ' is ready.',
}))

describe('team audio queue', () => {
  it('hands off the floor between actual speakers with no overlap or repeated history', async () => {
    post.mockResolvedValue('question')
    const first = Promise.withResolvers<void>()
    vi.mocked(speakReply).mockReturnValueOnce(first.promise)
    await connect(room())
    hear(new Blob())
    await settle()
    expect(post).toHaveBeenCalledWith(expect.objectContaining({ text: 'Update?' }), ['a', 'l'])
    call.update(room(replies))
    call.update(room(replies))
    expect(speakReply).toHaveBeenCalledOnce()
    expect(view?.detail).toBe('Ada speaking')
    expect(listen).toHaveBeenLastCalledWith(false)
    first.resolve()
    await settle()
    expect(vi.mocked(speakReply).mock.calls.map(([text, preset]) => [text, preset.voice.name])).toEqual([
      ['Ada is ready.', 'a'], ['Lin is ready.', 'l'],
    ])
    call.update(room(replies))
    expect(speakReply).toHaveBeenCalledTimes(2)
    expect(view?.status).toBe('listening')
  })

  it('stops queued speakers on hangup and does not reopen capture on a late completion', async () => {
    post.mockResolvedValue('question')
    const first = Promise.withResolvers<void>()
    vi.mocked(speakReply).mockReturnValueOnce(first.promise)
    await connect(room())
    hear(new Blob())
    await settle()
    call.update(room(replies))
    call.disconnect()
    first.resolve()
    await settle()
    expect(speakReply).toHaveBeenCalledOnce()
    expect(vi.mocked(speakReply).mock.calls[0][2].aborted).toBe(true)
    expect(view).toBeNull()
    expect(listen).toHaveBeenLastCalledWith(false)
  })

  it('keeps listening after an ambiguous name without posting or reopening the microphone', async () => {
    const target = room()
    target.snapshot.members = target.snapshot.members.map(member => ({ ...member, name: 'Jo ' + member.name }))
    vi.mocked(transcribeCallTurn).mockResolvedValueOnce('Jo, are you ready?').mockResolvedValueOnce('Jo Ada, status?')
    post.mockResolvedValue('question')
    await connect(target)
    expect(view?.guidance).toContain('say a name')
    hear(new Blob())
    await settle()
    expect(post).not.toHaveBeenCalled()
    expect(view?.guidance).toContain('full name')
    expect(view?.status).toBe('listening')
    expect(listen).toHaveBeenLastCalledWith(true)
    hear(new Blob())
    await settle()
    expect(post).toHaveBeenCalledWith(expect.anything(), ['a'])
    expect(view?.detail).toBe('Waiting for Jo Ada')
    expect(openCallMicrophone).toHaveBeenCalledOnce()
  })

  it('names the remaining speaker, resumes listening, then plays a delayed reply only once', async () => {
    post.mockResolvedValue('question')
    await connect(room())
    hear(new Blob())
    await settle()
    expect(view?.waitingFor).toEqual(['a', 'l'])
    call.update(room([replies[0]]))
    await settle()
    expect(view?.detail).toBe('Waiting for Lin')
    expect(view?.waitingFor).toEqual(['l'])
    await vi.advanceTimersByTimeAsync(60_000)
    expect(view?.status).toBe('listening')
    call.update(room(replies))
    await settle()
    call.update(room(replies))
    expect(vi.mocked(speakReply).mock.calls.map(([text]) => text)).toEqual(['Ada is ready.', 'Lin is ready.'])
    expect(view?.status).toBe('listening')
  })

  it('returns to listening after a partial delivery failure and reports a completely failed room', async () => {
    post.mockResolvedValue('question')
    await connect(room())
    hear(new Blob())
    await settle()
    const partial = room([replies[0]])
    partial.snapshot.deliveries = [{ agentId: 'l', status: 'failed', messageId: 'question' }] as TeamRoomSnapshot['deliveries']
    call.update(partial)
    await settle()
    expect(view?.status).toBe('listening')
    post.mockResolvedValue('second')
    hear(new Blob())
    await settle()
    const failed = room([replies[0]])
    failed.snapshot.deliveries = members.map(({ id }) => ({ agentId: id, status: 'failed', messageId: 'second' })) as TeamRoomSnapshot['deliveries']
    call.update(failed)
    expect(view?.status).toBe('error')
    expect(speakReply).toHaveBeenCalledOnce()
  })

  it('does not silently add someone or keep a removed person in a call', async () => {
    await connect(room())
    const changed = room()
    changed.snapshot.members = changed.snapshot.members.slice(1)
    call.update(changed)
    expect(view).toBeNull()
  })
})
