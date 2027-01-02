import { openCallMicrophone, transcribeCallTurn, type CallMicrophone } from './chat-call-audio'
import {
  callMembers, completedChatReply, sameConversation, takeTeamReplies, teamCallRecipients,
  type CallAgent, type CallSource, type PendingChatReply, type PendingTeamReply, type SpokenReply, type SpokenTurn,
} from './chat-call-routing'
import { deviceVoices, speakReply, type CallVoice } from './chat-call-speech'
import { createOptimisticMessageId } from './optimistic-chat-messages'

export interface ChatCallView {
  status: 'connecting' | 'listening' | 'thinking' | 'speaking' | 'error'
  title: string
  members: CallAgent[]
  waitingFor: readonly string[]
  guidance?: string
  speaker?: CallAgent
  detail: string
  micReady: boolean
  micActive: boolean
  assistantSpeaking: boolean
  error?: string
  toggleMic: () => void
  disconnect: () => void
  reconnect: () => void
  skip: () => void
  getPlaybackLevel: () => number
}

export function callTitle(source: CallSource) {
  return source.kind === 'team' ? source.snapshot.room.name : source.agent?.name || 'Jait'
}

/** One owner and one audio pipeline for the lifetime of a composer call. */
export class ChatCall {
  private connection = new AbortController()
  private microphone?: CallMicrophone
  private voices = new Map<string, CallVoice>()
  private muted = false
  private createdId?: string
  private input?: AbortController
  private sending = false
  private pending?: PendingChatReply
  private teamTurns: PendingTeamReply[] = []
  private awaiting = new Set<string>()
  private guidance?: string
  private deadline?: ReturnType<typeof setTimeout>
  private queue: SpokenReply[] = []
  private playback?: AbortController
  private playing?: SpokenReply
  private pulse = 0
  private lastView?: ChatCallView
  private readonly members: CallAgent[]

  constructor(
    readonly owner: string,
    private source: CallSource,
    private readonly token: string,
    private readonly publish: (view: ChatCallView | null) => void,
  ) {
    this.members = callMembers(source).map(({ id, name, avatar }) => ({ id, name, avatar }))
  }

  connect = async () => {
    const { signal } = this.connection
    this.render()
    const timeout = setTimeout(() => {
      if (!signal.aborted) this.fail(new Error('Audio did not start. Check microphone access and retry.'))
    }, 30_000)
    signal.addEventListener('abort', () => clearTimeout(timeout), { once: true })
    try {
      const [mic, voices] = await Promise.all([
        openCallMicrophone(signal, blob => void this.hear(blob), reason => {
          if (!signal.aborted) this.fail(new Error(reason))
        }),
        deviceVoices(this.members.map(member => member.id), signal),
      ])
      if (signal.aborted) return
      this.microphone = mic
      this.voices = voices
      this.advance()
    } catch (error) {
      if (!signal.aborted) this.fail(error)
    } finally { clearTimeout(timeout) }
  }

  update(source: CallSource | undefined) {
    if (!source || !sameConversation(this.source, source, this.createdId)) return this.disconnect()
    if (source.kind === 'team') {
      // Typing in the composer does not change the room history.
      if (this.source.kind === 'team' && this.source.snapshot === source.snapshot) {
        this.source = source
        return
      }
      const current = callMembers(source)
      // Do not silently add someone to a live call or keep speaking as someone who left.
      if (current.length !== this.members.length || current.some(member =>
        !this.members.some(original => original.id === member.id))) return this.disconnect()
    }
    this.source = source
    if (this.connection.signal.aborted || !this.microphone) return
    this.advance()
  }

  private async hear(audio: Blob) {
    if (this.connection.signal.aborted || this.muted || this.input || this.playback || this.sending) return
    const input = new AbortController()
    this.input = input
    this.render()
    const { signal } = this.connection
    try {
      const sessionId = this.source.kind === 'team' ? 'team-room:' + this.source.snapshot.room.id : this.source.sessionId
      const text = await transcribeCallTurn(audio, this.token, sessionId ?? 'voice-input', input.signal)
      if (input.signal.aborted || signal.aborted || !text) return
      this.sending = true
      this.guidance = undefined
      this.render()
      const source = this.source
      const turn: SpokenTurn = {
        text, signal, clientMessageId: createOptimisticMessageId('user'),
        onCreated: id => { if (!signal.aborted) this.createdId = id },
      }
      if (source.kind === 'team') {
        let recipients: string[]
        try {
          recipients = teamCallRecipients(text, source.snapshot.members)
        } catch (error) {
          // A name can be corrected on the next turn without reconnecting audio.
          this.guidance = error instanceof Error ? error.message : 'Try saying the full name.'
          return
        }
        const messageId = await source.send(turn, recipients)
        if (signal.aborted) return
        this.teamTurns.push({ messageId, recipients: new Set(recipients), seen: new Set() })
        this.awaiting = new Set(recipients)
      } else {
        if (source.busy || source.loading) throw new Error('The chat is busy. Wait for it to finish and retry.')
        const result = await source.send(turn)
        if (signal.aborted) return
        if (result === 'queued') throw new Error('Your message was queued. Follow it in the chat.')
        if (result !== 'sent') throw new Error('Could not confirm delivery. Check the chat before trying again.')
        this.pending = {
          text, clientMessageId: turn.clientMessageId,
          previousUsers: source.kind === 'thread' ? new Set(source.messages.map(message => message.id)) : undefined,
        }
      }
      this.deadline = setTimeout(() => {
        if (signal.aborted) return
        this.deadline = undefined
        // Slow team work can continue in the room. Keep accepting matching late replies.
        this.awaiting.clear()
        this.advance()
      }, 60_000)
    } catch (error) {
      if (!signal.aborted && !input.signal.aborted) this.fail(error)
    } finally {
      if (this.input === input) {
        this.input = undefined
        this.sending = false
        if (!signal.aborted) this.advance()
      }
    }
  }

  private collectReplies() {
    const source = this.source
    if (source.kind === 'team') {
      const { snapshot } = source
      const latest = this.teamTurns.at(-1)
      this.teamTurns = this.teamTurns.filter(turn => {
        const replies = takeTeamReplies(snapshot, turn)
        const deliveries = snapshot.deliveries.filter(item => item.messageId === turn.messageId)
        if (turn === latest) {
          for (const reply of replies) if (reply.agent) this.awaiting.delete(reply.agent.id)
          const failed = deliveries.filter(item => ['failed', 'blocked', 'interrupted', 'cancelled'].includes(item.status))
          for (const item of failed) this.awaiting.delete(item.agentId)
          if (failed.length === turn.recipients.size && !turn.seen.size) throw new Error('The team could not respond. Check the room.')
        }
        this.queue.push(...replies)
        // Keep delayed work eligible for playback, without scanning completed
        // conversations again on every room refresh in a long call.
        return turn === latest || deliveries.length < turn.recipients.size
          || deliveries.some(item => item.status === 'queued' || item.status === 'running')
      })
    } else if (this.pending) {
      const text = completedChatReply(source, this.pending)
      if (text) {
        this.pending = undefined
        this.queue.push({ text, agent: source.agent })
      } else if (this.deadline === undefined && !source.busy && !source.loading) {
        throw new Error('No spoken reply arrived. Check the chat and retry.')
      }
    }
    if (!this.pending && !this.awaiting.size) clearTimeout(this.deadline)
  }

  private advance() {
    if (this.connection.signal.aborted || !this.microphone) return
    try { this.collectReplies() }
    catch (error) { this.fail(error); return }
    if (!this.input && !this.playback && this.queue.length) {
      void this.play(this.queue.shift()!)
      return
    }
    this.render()
  }

  private async play(reply: SpokenReply) {
    const playback = new AbortController()
    this.playback = playback
    this.playing = reply
    this.pulse = 0
    this.render()
    try {
      const voice = this.voices.get(reply.agent?.id ?? '')
      if (!voice) throw new Error('No voice is available for this speaker.')
      await speakReply(reply.text, voice, playback.signal, () => { this.pulse = performance.now() })
    } catch (error) {
      if (!playback.signal.aborted) this.fail(error)
    } finally {
      if (this.playback === playback) {
        this.playback = undefined
        this.playing = undefined
        this.advance()
      }
    }
  }

  private describe(error?: string): [ChatCallView['status'], string] {
    if (error) return ['error', error]
    if (!this.microphone) return ['connecting', 'Connecting…']
    if (this.playing) return ['speaking', (this.playing.agent?.name ?? 'Jait') + ' speaking']
    if (this.input) return ['thinking', this.sending ? 'Sending…' : 'Transcribing…']
    if (this.awaiting.size) {
      const remaining = this.awaiting.size === 1 && this.members.find(member => this.awaiting.has(member.id))
      return ['thinking', 'Waiting for ' + (remaining ? remaining.name : this.awaiting.size + ' replies')]
    }
    const busy = this.source.kind !== 'team' && (this.source.busy || this.source.loading)
    if (this.pending || busy) return ['thinking', 'Thinking…']
    return ['listening', this.muted ? 'Mic muted' : 'Listening']
  }

  private render(error?: string) {
    const [status, detail] = this.describe(error)
    const micActive = Boolean(this.microphone && !this.muted)
    const speaker = this.playing?.agent
    const last = this.lastView
    if (last && last.status === status && last.detail === detail && last.micActive === micActive
      && last.speaker === speaker && last.waitingFor.length === this.awaiting.size) return
    this.microphone?.listen(status === 'listening' && micActive)
    this.lastView = {
      status, detail, speaker, members: this.members, title: callTitle(this.source), error,
      waitingFor: [...this.awaiting],
      guidance: status === 'listening' && micActive && this.source.kind === 'team'
        ? this.guidance ?? (this.members.length > 10 ? 'Say up to ten names first.'
          : this.members.length > 1 ? 'Ask everyone or say a name first.' : undefined)
        : undefined,
      micReady: Boolean(this.microphone), micActive, assistantSpeaking: Boolean(this.playing),
      toggleMic: this.toggleMic, disconnect: this.disconnect, reconnect: this.reconnect, skip: this.skip,
      getPlaybackLevel: () => Math.max(0, 1 - (performance.now() - this.pulse) / 280),
    }
    this.publish(this.lastView)
  }

  private toggleMic = () => {
    if (!this.microphone) return
    this.muted = !this.muted
    if (this.muted && !this.sending) {
      this.input?.abort()
      this.input = undefined
    }
    this.advance()
  }

  private skip = () => { this.playback?.abort() }

  private release() {
    clearTimeout(this.deadline)
    this.connection.abort()
    this.input?.abort()
    this.playback?.abort()
    this.input = this.playback = this.microphone = this.playing = this.pending = undefined
    this.sending = false
    this.queue = []
    this.guidance = undefined
    this.teamTurns = []
    this.awaiting.clear()
  }

  private fail(error: unknown) {
    this.release()
    this.render(error instanceof Error ? error.message : 'Call failed. Please retry.')
  }

  private reconnect = () => {
    if (!this.connection.signal.aborted) return
    this.connection = new AbortController()
    void this.connect()
  }

  disconnect = () => {
    this.release()
    this.publish(null)
  }
}
