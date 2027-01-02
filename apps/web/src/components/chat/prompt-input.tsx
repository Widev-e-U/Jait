import { guideTarget } from '@/components/app-shell/guide-targets'
import { readBlobDataUrl } from '@/lib/blob-to-base64'
import { collectAttachments } from './attachment-list'
import { Dialog } from '@/components/ui/dialog'
import { ImageViewerContent } from './image-viewer'
import { createInlineImageNode, createInlineNodeRef, readInlineImageNode } from './prompt-input-image'
import { EmojiPickerPanel } from '../messenger/messenger-emoji-picker'
import { mergeAttachmentsIntoSegments } from '@/lib/message-segment-builders'
import { createPastedTextAttachment, isLongPaste } from '@/lib/pasted-text-attachment'
import { useState, useRef, useEffect, useLayoutEffect, useCallback, useMemo, useImperativeHandle, forwardRef, type ReactNode } from 'react'
import { ArrowUp, CornerDownLeft, ListPlus, Mic, MicOff, Phone, PhoneOff, Square, Loader2, Paperclip, Copy, Check, MessagesSquare, GitFork, GitBranch, ChevronUp, Keyboard, Smile } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { createLoadingIndicator, LoadingIndicator } from '@/components/ui/loading-state'
import { TooltipProvider, TooltipHint } from '@/components/ui/tooltip'
import { DelegatedTooltip } from '@/components/ui/delegated-tooltip'
import { Popover, PopoverAnchor, PopoverContent } from '@/components/ui/popover'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Kbd } from '@/components/ui/kbd'
import { ModeSelector } from '@/components/chat/mode-selector'
import type { ChatMode } from '@/components/chat/mode-selector'
import { StyleSelector } from '@/components/chat/style-selector'
import { SendTargetSelector, type SendTarget } from '@/components/chat/send-target-selector'
import { ChatNodeSelector } from '@/components/chat/chat-node-selector'
import { usePersonalChatNode } from '@/hooks/usePersonalChatNode'
import { ProviderModelSelector } from '@/components/chat/provider-model-selector'
import { ProviderRuntimeSelector } from '@/components/chat/provider-runtime-selector'
import type { ProviderId, RuntimeMode } from '@/lib/agents-api'
import type { RepositoryRuntimeInfo } from '@/lib/automation-repositories'
import type { SessionInfo, ChatAttachment } from '@/hooks/useChat'
import { FileIcon, FolderIcon, fileIconUrl, folderIconUrl } from '@/components/icons/file-icons'
import { useIsMobile } from '@/hooks/useIsMobile'
import { formatSessionChatSelectionLabel, type SessionReasoningEffort } from '@/lib/session-chat-selection'
import { cn } from '@/lib/utils'
import { alternateStreamingAction, resolvePromptSubmitAction, type DefaultStreamingAction } from '@/lib/prompt-submit-routing'
import { JAIT_TERMINAL_REF_MIME, JAIT_PROJECT_REF_MIME, JAIT_CHAT_REF_MIME, JAIT_TEAM_REF_MIME } from '@/lib/jait-dnd'
import { AgentAvatar, agentAvatarSvgString } from '@/components/manager/agent-avatar'
import { filterTeamMentionMembers } from '@/lib/team-mentions'
import { getAttachmentDraftForKey, persistAttachmentDraft } from '@/lib/prompt-input-attachment-draft'
import { API_URL } from '@/lib/gateway-url'
import { getAuthToken } from '@/lib/auth-token'
import {
  JAIT_REF_MIME,
  formatLineRange,
  normalizeUserMessageSegments,
  parseUserMessageClipboardPayload,
  parseUserMessageMarkdown,
  serializeUserMessageSegmentsForClipboard,
  serializeUserMessageSegmentsToMarkdown,
  type UserMessageSegment,
  type UserTerminalReference,
  type UserProjectReference,
  type UserSkillReference,
  type UserChatReference,
  type UserTeamReference,
  type UserImageAttachment,
  type UserFileAttachment,
} from '@/lib/user-message-segments'
import { getPromptDraftSignature, shouldSyncComposerDraft } from '@/lib/prompt-input-draft'
import { COMPOSER_BULLET, bulletsToMarkdown, resolveListLineBreak, shouldAutoBullet } from '@/lib/prompt-list-format'
import { getRootCaretOffsetAfterChipRemoval, shouldRemovePreviousChipOnBackspace } from './prompt-input-selection'
import { getChatComposerActiveFrameClassName } from './message-edit-layout'
import type { ResponseStyle } from '@jait/shared'


/** Stable empty array so the default prop doesn't create a new reference each render. */
const EMPTY_FILES: ReferencedFile[] = []
/** Stable empty array for the default skills prop. */
const EMPTY_SKILLS: PromptSkill[] = []

export interface ReferencedFile {
  path: string
  name: string
  kind?: 'file' | 'dir'
  lineRange?: { startLine: number; endLine: number }
}

/** A skill available for `/` slash-command invocation in the composer. */
export interface PromptSkill {
  id: string
  name: string
  description: string
}

/** A person offered by the '@' popup when mentionMembers is set (team chat). */
export interface PromptMentionMember {
  id: string
  name: string
  avatar?: string | null
  role?: string | null
}

type PromptChipReference =
  | ReferencedFile
  | ({ type: 'project' } & UserProjectReference)
  | ({ type: 'terminal' } & UserTerminalReference)
  | ({ type: 'chat' } & UserChatReference)
  | ({ type: 'team' } & UserTeamReference)
  | ({ type: 'skill' } & UserSkillReference)

interface PromptInputProps {
  /** Only assistant chats resolve project, file and session references. */
  variant?: 'assistant' | 'messenger' | 'meeting'
  /** Narrow desktop windows still use a physical keyboard. */
  enterToSend?: boolean
  attachmentLabel?: string
  attachmentAccept?: string
  contextLabel?: ReactNode
  layout?: 'compact' | 'standard'
  messengerService?: string
  /** Optional direct file transport, e.g. encrypted Matrix uploads (never the AI attachment path). */
  onFilesSelected?: (files: File[]) => void
  maxPastedImageBytes?: number

  value: string
  onChange: (value: string) => void
  onSubmit: (chipFiles?: ReferencedFile[], attachments?: ChatAttachment[], segments?: UserMessageSegment[]) => void
  /** Editors retain their draft until the parent finishes saving and closes them. */
  clearOnSubmit?: boolean
  /** Optional label for the submit action in an editor. */
  submitLabel?: string
  onStop?: () => void
  /** Queue a message while the agent is busy. */
  onQueue?: (chipFiles?: ReferencedFile[], attachments?: ChatAttachment[], segments?: UserMessageSegment[]) => void
  /** Steer the running agent with the currently typed content (applied immediately while streaming). */
  onSteer?: (chipFiles?: ReferencedFile[], attachments?: ChatAttachment[], segments?: UserMessageSegment[]) => void
  /** Open a tool-free conversation and clear this draft only when accepted. */
  onSideQuestion?: (text: string, accepted: () => void, editor: HTMLElement) => void
  /** Fork the running session and ask the typed content as a parallel question branch. */
  onAskInParallel?: (chipFiles?: ReferencedFile[], attachments?: ChatAttachment[], segments?: UserMessageSegment[]) => void
  /** Submit the typed content into a fresh thread (used when the streaming default action is "thread"). */
  onThreadSubmit?: (chipFiles?: ReferencedFile[], attachments?: ChatAttachment[], segments?: UserMessageSegment[]) => void
  isLoading?: boolean
  /** Locks just the submit button and shows a spinner while chat state is still becoming ready. */
  submitLoading?: boolean
  submitDisabled?: boolean
  /** Locks the provider/model selector and shows a spinner while the chat's saved provider is loading. */
  providerLoading?: boolean
  disabled?: boolean
  controlsDisabled?: boolean
  /** Threads use their repository execution device rather than personal session settings. */
  allowPersonalChatNode?: boolean
  /** Device picked for a personal chat that has no session yet. Used only while `chatId` is empty. */
  draftChatNodeId?: string
  /** Enables the device picker before the first message and reports the draft pick. Required for the draft picker to show. */
  onDraftChatNodeChange?: (nodeId: string) => void
  placeholder?: string
  className?: string
  /** Background used for the composer when it draws its own surface. */
  surfaceClassName?: string
  footerLeadingContent?: ReactNode
  footerTrailingContent?: ReactNode
  /** A single icon menu immediately before Send or Stop. */
  actionMenu?: ReactNode
  voiceCall?: { label: string; active: boolean; disabled: boolean; onClick: () => void }
  onVoiceInput?: () => void
  voiceInputDisabled?: boolean
  /** True while mic is actively recording */
  voiceRecording?: boolean
  /** Smoothed waveform values for the live mic preview */
  voiceLevels?: number[]
  /** True while audio is being transcribed */
  voiceTranscribing?: boolean
  /** Called when user clicks "Done" to stop recording */
  onVoiceStop?: (onTranscript: (text: string) => void) => void
  /** Cancel the pending transcription and discard its result. */
  onVoiceCancel?: () => void
  /** Stop dictation and deliver its transcript to this composer for submission. */
  onVoiceSend?: (onTranscript: (text: string) => void) => void
  mode?: ChatMode
  onModeChange?: (mode: ChatMode) => void
  sendTarget?: SendTarget
  onSendTargetChange?: (target: SendTarget) => void
  showSendTargetSelector?: boolean
  /** User-configured default action for Enter/send while a session is streaming. */
  defaultStreamingAction?: DefaultStreamingAction
  provider?: ProviderId
  onProviderChange?: (provider: ProviderId) => void
  responseStyle?: ResponseStyle
  onResponseStyleChange?: (style: ResponseStyle) => void
  providerRuntimeMode?: RuntimeMode
  onProviderRuntimeModeChange?: (mode: RuntimeMode) => void
  /** Locks only the runtime-mode selector (e.g. persona threads are forced to full-access) while provider/model stay editable. */
  runtimeSelectorDisabled?: boolean
  /** Model override for CLI providers (codex / claude-code). */
  cliModel?: string | null
  onCliModelChange?: (model: string | null) => void
  /**
   * Whether the picker may auto-replace an invalid/missing model with the
   * provider default (and report it via onCliModelChange). Agent-profile
   * pickers pass false: a provider pick stays pending until the user
   * explicitly chooses a model, so auto-selection must not commit it.
   */
  reconcileProviderModelSelection?: boolean
  reasoningEffort?: SessionReasoningEffort | null
  onReasoningEffortChange?: (reasoningEffort: SessionReasoningEffort | null) => void
  /** Scoped runtime info for the selected repo (Manager mode). */
  repoRuntime?: RepositoryRuntimeInfo | null
  /** Called when user wants to move the repo to the gateway. */
  onMoveToGateway?: () => void
  /** Active session info — shows where the current session is running. */
  sessionInfo?: SessionInfo | null
  /** Node ID of the open project (scopes CLI providers to that device). */
  projectNodeId?: string
  terminalChat?: boolean
  /** Project ID used to restore project-scoped model preferences. */
  projectId?: string | null
  /** Active chat/thread id — surfaced via a subtle copy button for quick handoff. */
  chatId?: string | null
  /** Display name for the currently selected project. */
  projectName?: string | null
  /** Full path for the currently selected project, used as hover context. */
  projectPath?: string | null
  /** All files available for @ mention (pre-loaded from visible tree) */
  availableFiles?: ReferencedFile[]
  /** Ordered text/file segments for restoring an existing draft. */
  segments?: UserMessageSegment[]
  /** Attachments shown when the composer first mounts (used when editing a sent message). */
  initialAttachments?: ChatAttachment[]
  /** Lazy search across the entire project directory */
  onSearchFiles?: (query: string, limit: number, signal?: AbortSignal) => Promise<ReferencedFile[]>
  /** Whether a project directory is currently open — @ mentions only work when true */
  projectOpen?: boolean
  /** People offered by the '@' popup instead of files. When set (even empty), '@' lists these members and never searches files. */
  mentionMembers?: readonly PromptMentionMember[]
  /** Installed/enabled skills offered by the `/` slash-command menu. */
  availableSkills?: PromptSkill[]
  /** Stable key for preserving local attachment draft state across remounts. */
  draftStateKey?: string
  /** Bumped when the parent externally changes `value` (e.g. clear on submit). */
  syncKey?: number
  /** When true the input sits inside a shared composer surface and should not draw its own outer border. */
  merged?: boolean
}

/* ------------------------------------------------------------------ */
/* Helpers                                                             */
/* ------------------------------------------------------------------ */

/** Build a non-editable inline chip DOM node for a file reference. */
function getChipRefKey(ref: PromptChipReference): string {
  const lineRange = 'lineRange' in ref ? ref.lineRange : undefined
  const rangeKey = lineRange ? `:L${lineRange.startLine}-L${lineRange.endLine}` : ''
  if ('type' in ref && ref.type === 'project') return `project:${ref.path}`
  if ('type' in ref && ref.type === 'terminal') {
    const selectionKey = ref.selectedText ? `:${hashString(ref.selectedText)}` : ''
    return `terminal:${ref.terminalId}${rangeKey}${selectionKey}`
  }
  if ('type' in ref && ref.type === 'chat') return `chat:${ref.sessionId}`
  if ('type' in ref && ref.type === 'team') return `team:${ref.roomId}`
  if ('type' in ref && ref.type === 'skill') return `skill:${ref.id}`
  return `file:${ref.path}${rangeKey}`
}

/** Normalize a skill id/name to a `/slash-token` (kebab-case, matches gateway). */
function skillSlug(value: string): string {
  return value.toLowerCase().trim().replace(/[\s_]+/g, '-').replace(/[^a-z0-9-]/g, '')
}

function hashString(value: string): string {
  let hash = 5381
  for (let i = 0; i < value.length; i++) {
    hash = ((hash << 5) + hash) ^ value.charCodeAt(i)
  }
  return (hash >>> 0).toString(36)
}

/** Noneditable file chip. Like an inline image, it sits in the text flow and carries its own remove button. */
function createInlineAttachmentNode(attachment: UserFileAttachment, onRemove: (refKey: string) => void): HTMLSpanElement {
  const chip = document.createElement('span')
  const refKey = createInlineNodeRef('attachment')
  chip.contentEditable = 'false'
  chip.dataset.chipRef = refKey
  chip.dataset.segmentType = 'attachment'
  chip.dataset.chipName = attachment.name
  chip.dataset.attachmentMime = attachment.mimeType
  chip.dataset.attachmentData = attachment.data
  chip.dataset.tooltip = attachment.name
  chip.className = 'mx-0.5 inline-flex max-w-full items-center gap-1 rounded border border-border bg-muted/45 px-1 py-0.5 align-middle select-none text-sm'

  const icon = document.createElement('img')
  icon.src = fileIconUrl(attachment.name)
  icon.alt = ''
  icon.draggable = false
  icon.className = 'h-[1em] w-[1em] shrink-0'
  chip.appendChild(icon)

  const label = document.createElement('span')
  label.className = 'min-w-0 max-w-[min(200px,40vw)] truncate'
  label.textContent = attachment.name
  chip.appendChild(label)

  const remove = document.createElement('button')
  remove.type = 'button'
  remove.setAttribute('aria-label', `Remove ${attachment.name}`)
  remove.className = 'rounded p-1 text-muted-foreground hover:bg-destructive/10 hover:text-destructive'
  remove.textContent = '×'
  remove.addEventListener('mousedown', (event) => event.preventDefault())
  remove.addEventListener('click', (event) => {
    event.preventDefault()
    event.stopPropagation()
    onRemove(refKey)
  })
  chip.appendChild(remove)
  return chip
}

/** Reads a file chip back into a segment. An empty file has empty data, but it must still be sent. */
function readInlineAttachmentNode(node: HTMLElement): ({ type: 'attachment' } & UserFileAttachment) | null {
  const { attachmentMime, attachmentData, chipName } = node.dataset
  if (attachmentData === undefined) return null
  return { type: 'attachment', name: chipName || 'Attachment', mimeType: attachmentMime || 'application/octet-stream', data: attachmentData }
}

function createChipNode(file: PromptChipReference | ({ type: 'image' } & UserImageAttachment) | ({ type: 'attachment' } & UserFileAttachment), onRemove?: (refKey: string) => void): HTMLSpanElement {
  if ('type' in file && file.type === 'image') return createInlineImageNode(file, onRemove ?? (() => {}))
  if ('type' in file && file.type === 'attachment') return createInlineAttachmentNode(file, onRemove ?? (() => {}))
  const chip = document.createElement('span')
  chip.contentEditable = 'false'
  const refKey = getChipRefKey(file)
  chip.setAttribute('data-chip-ref', refKey)
  if ('type' in file && file.type === 'project') {
    chip.setAttribute('data-segment-type', 'project')
    chip.setAttribute('data-project-path', file.path)
    chip.setAttribute('data-chip-name', file.name)
  } else if ('type' in file && file.type === 'terminal') {
    chip.setAttribute('data-segment-type', 'terminal')
    chip.setAttribute('data-terminal-id', file.terminalId)
    chip.setAttribute('data-chip-name', file.name)
    if (file.projectRoot) chip.setAttribute('data-project-root', file.projectRoot)
    if (file.lineRange) {
      chip.setAttribute('data-line-start', String(file.lineRange.startLine))
      chip.setAttribute('data-line-end', String(file.lineRange.endLine))
    }
    if (file.selectedText) chip.setAttribute('data-selected-text', file.selectedText)
  } else if ('type' in file && file.type === 'chat') {
    chip.setAttribute('data-segment-type', 'chat')
    chip.setAttribute('data-chat-id', file.sessionId)
    chip.setAttribute('data-chip-name', file.name)
    if (file.avatar) chip.setAttribute('data-agent-avatar', file.avatar)
  } else if ('type' in file && file.type === 'team') {
    chip.setAttribute('data-segment-type', 'team')
    chip.setAttribute('data-team-id', file.roomId)
    chip.setAttribute('data-chip-name', file.name)
    if (file.avatars?.length) chip.setAttribute('data-team-avatars', file.avatars.join(','))
  } else if ('type' in file && file.type === 'skill') {
    chip.setAttribute('data-segment-type', 'skill')
    chip.setAttribute('data-skill-id', file.id)
    chip.setAttribute('data-chip-name', file.name)
  } else {
    chip.setAttribute('data-segment-type', 'file')
    chip.setAttribute('data-file-path', file.path)
    chip.setAttribute('data-chip-name', file.name)
    if (file.kind) chip.setAttribute('data-kind', file.kind)
    if (file.lineRange) {
      chip.setAttribute('data-line-start', String(file.lineRange.startLine))
      chip.setAttribute('data-line-end', String(file.lineRange.endLine))
    }
  }
  chip.className =
    'inline-flex items-center gap-1.5 align-middle text-xs font-medium leading-normal mx-[2px] rounded-md border border-border/70 bg-muted/45 pl-2 pr-1 py-1 text-foreground cursor-default whitespace-nowrap transition-colors'

  // Icon (file or folder)
  const icon = document.createElement('span')
  icon.className = 'inline-flex items-center shrink-0'
  if ('type' in file && file.type === 'terminal') {
    icon.innerHTML = '<svg xmlns="http://www.w3.org/2000/svg" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" class="h-3.5 w-3.5 text-muted-foreground"><path d="M4 17l6-6-6-6"/><path d="M12 19h8"/></svg>'
  } else if ('type' in file && file.type === 'chat') {
    icon.innerHTML = file.avatar
      ? agentAvatarSvgString(file.avatar, 20)
      : '<svg xmlns="http://www.w3.org/2000/svg" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class="h-3.5 w-3.5 text-muted-foreground"><path d="M22 17a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 21.286V5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2z"/></svg>'
  } else if ('type' in file && file.type === 'team') {
    icon.innerHTML = file.avatars?.length
      ? file.avatars.slice(0, 4).map((avatar, avatarIndex) => `<span class="inline-block shrink-0${avatarIndex ? ' -ml-2.5' : ''}">${agentAvatarSvgString(avatar, 20)}</span>`).join('')
      : '<svg xmlns="http://www.w3.org/2000/svg" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class="h-3.5 w-3.5 text-muted-foreground"><path d="M16 10a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 14.286V4a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2z"/><path d="M20 9a2 2 0 0 1 2 2v10.286a.71.71 0 0 1-1.212.502l-2.202-2.202A2 2 0 0 0 17.172 19H10a2 2 0 0 1-2-2v-1"/></svg>'
  } else if ('type' in file && file.type === 'skill') {
    icon.innerHTML = '<svg xmlns="http://www.w3.org/2000/svg" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" class="h-3.5 w-3.5 text-muted-foreground"><path d="M12 7v14"/><path d="M3 18a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h5a4 4 0 0 1 4 4 4 4 0 0 1 4-4h5a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1h-6a3 3 0 0 0-3 3 3 3 0 0 0-3-3z"/></svg>'
  } else if ('type' in file && file.type === 'project') {
    // Same outline folder as project rows in the sidebar.
    icon.innerHTML = '<svg xmlns="http://www.w3.org/2000/svg" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class="h-3.5 w-3.5 text-muted-foreground"><path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/></svg>'
  } else {
    const image = document.createElement('img')
    image.src = 'kind' in file && file.kind === 'dir' ? folderIconUrl(file.name) : fileIconUrl(file.name)
    image.alt = ''
    image.className = 'h-3.5 w-3.5'
    image.draggable = false
    icon.appendChild(image)
  }
  chip.appendChild(icon)

  // Name label
  const label = document.createElement('span')
  label.className = 'truncate max-w-[180px] -my-0.5 py-0.5'
  const lineRangeLabel = 'lineRange' in file ? formatLineRange(file.lineRange) : ''
  label.textContent = 'type' in file && file.type === 'skill'
    ? `/${file.name}`
    : lineRangeLabel ? `${file.name}:${lineRangeLabel.replace(/^lines? /, '')}` : file.name
  chip.appendChild(label)

  // Remove button
  const btn = document.createElement('button')
  btn.type = 'button'
  btn.className = 'inline-flex items-center p-0.5 rounded hover:bg-foreground/10 transition-colors text-muted-foreground hover:text-foreground'
  btn.innerHTML = '<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/></svg>'
  btn.addEventListener('mousedown', (e) => {
    e.preventDefault()
    e.stopPropagation()
  })
  btn.addEventListener('click', (e) => {
    e.preventDefault()
    e.stopPropagation()
    if (onRemove) onRemove(refKey)
    else chip.remove()
  })
  chip.appendChild(btn)

  return chip
}

/** Extract plain text from the editable div, ignoring chip nodes. */
function getTextFromEditable(el: HTMLElement): string {
  return bulletsToMarkdown(collectEditableText(el))
}

function collectEditableText(el: HTMLElement): string {
  let text = ''
  const children = el.childNodes
  for (let i = 0; i < children.length; i++) {
    const node = children[i]
    if (node.nodeType === Node.TEXT_NODE) {
      text += node.textContent ?? ''
    } else if (node instanceof HTMLElement) {
      if (node.hasAttribute('data-chip-ref')) {
        // Skip chips — they're represented separately
        continue
      } else if (node.tagName === 'BR') {
        // Ignore trailing <br> that browsers insert in empty/end-of contentEditable
        const isLast = i === children.length - 1
        if (!isLast) text += '\n'
      } else {
        text += collectEditableText(node)
      }
    }
  }
  return text
}

/** Text of the caret's line up to the caret (chips count as one character). */
function getLineBeforeCaret(el: HTMLElement): string | null {
  const selection = window.getSelection()
  if (!selection || selection.rangeCount === 0) return null
  const range = selection.getRangeAt(0)
  if (!range.collapsed || (range.startContainer !== el && !el.contains(range.startContainer))) return null
  const before = document.createRange()
  before.selectNodeContents(el)
  before.setEnd(range.startContainer, range.startOffset)
  const read = (node: Node): string => {
    if (node.nodeType === Node.TEXT_NODE) return node.textContent ?? ''
    if (!(node instanceof HTMLElement)) return Array.from(node.childNodes).map(read).join('')
    if (node.hasAttribute('data-chip-ref')) return '￼'
    if (node.tagName === 'BR') return '\n'
    return Array.from(node.childNodes).map(read).join('')
  }
  const text = read(before.cloneContents())
  return text.slice(text.lastIndexOf('\n') + 1)
}

/** Insert a `<br>` (plus an optional list prefix) at the caret. */
function insertLineBreakAtCaret(prefix: string) {
  const selection = window.getSelection()
  if (!selection || selection.rangeCount === 0) return
  const range = selection.getRangeAt(0)
  range.deleteContents()
  const br = document.createElement('br')
  range.insertNode(br)
  const caret = document.createRange()
  if (prefix) {
    const text = document.createTextNode(prefix)
    br.after(text)
    caret.setStart(text, prefix.length)
  } else {
    // Empty text nodes left by `insertNode` make Chrome snap the caret back to
    // the previous line, and a trailing <br> renders no line of its own.
    let next = br.nextSibling
    while (next && next.nodeType === Node.TEXT_NODE && !next.textContent) {
      const following = next.nextSibling
      next.remove()
      next = following
    }
    if (!next) br.after(document.createElement('br'))
    caret.setStartAfter(br)
  }
  caret.collapse(true)
  selection.removeAllRanges()
  selection.addRange(caret)
}

/**
 * Delete `count` characters directly before the caret without crossing a line
 * break or chip (`selection.modify` would also swallow the preceding `<br>`).
 */
function deleteBeforeCaret(count: number): boolean {
  const selection = window.getSelection()
  if (!selection || selection.rangeCount === 0 || count <= 0) return false
  const range = selection.getRangeAt(0)
  let node: Node = range.startContainer
  let offset = range.startOffset
  if (node.nodeType !== Node.TEXT_NODE) {
    const previous = node.childNodes[offset - 1]
    if (!previous || previous.nodeType !== Node.TEXT_NODE) return false
    node = previous
    offset = previous.textContent?.length ?? 0
  }
  const text = node.textContent ?? ''
  if (offset < count) return false
  node.textContent = text.slice(0, offset - count) + text.slice(offset)
  // An emptied last line after a <br> would not render; keep it alive.
  // (`range.insertNode` leaves empty text nodes behind, so skip those.)
  let next = node.nextSibling
  while (next && next.nodeType === Node.TEXT_NODE && !next.textContent) next = next.nextSibling
  if (!node.textContent && !next && node.previousSibling?.nodeName === 'BR') {
    (node as Text).after(document.createElement('br'))
  }
  const caret = document.createRange()
  caret.setStart(node, offset - count)
  caret.collapse(true)
  selection.removeAllRanges()
  selection.addRange(caret)
  return true
}

/** Swap the `- ` just typed at the start of a line for a bullet. */
function replaceDashWithBullet() {
  const selection = window.getSelection()
  if (!selection || selection.rangeCount === 0) return false
  const range = selection.getRangeAt(0)
  const node = range.startContainer
  const offset = range.startOffset
  if (node.nodeType !== Node.TEXT_NODE || offset < 2) return false
  const text = node.textContent ?? ''
  node.textContent = `${text.slice(0, offset - 2)}${COMPOSER_BULLET} ${text.slice(offset)}`
  const caret = document.createRange()
  caret.setStart(node, offset)
  caret.collapse(true)
  selection.removeAllRanges()
  selection.addRange(caret)
  return true
}

/** Strip zero-width and invisible formatting characters. */
function stripInvisible(s: string): string {
  return s.replace(/[\u200B\u200C\u200D\uFEFF]/g, '')
}

/** Check if a text string is empty (ignoring only zero-width chars). */
function isTextEmpty(s: string): boolean {
  return stripInvisible(s).length === 0
}

/** Get file paths from all chip nodes in the editable div. */
function getChipPaths(el: HTMLElement): string[] {
  const paths: string[] = []
  el.querySelectorAll('[data-segment-type="file"][data-file-path]').forEach((chip) => {
    paths.push(chip.getAttribute('data-file-path')!)
  })
  return paths
}

/** Get all chip file references from the editable div. */
function getChipFiles(el: HTMLElement): ReferencedFile[] {
  const files: ReferencedFile[] = []
  el.querySelectorAll('[data-segment-type="file"][data-file-path]').forEach((chip) => {
    const kind = chip.getAttribute('data-kind')
    files.push({
      path: chip.getAttribute('data-file-path')!,
      name: chip.getAttribute('data-chip-name') || chip.getAttribute('data-file-path')!.split(/[\\/]/).pop()!,
      ...(kind === 'file' || kind === 'dir' ? { kind } : {}),
      ...readChipLineRange(chip as HTMLElement),
    })
  })
  return files
}

function getComposerSegments(el: HTMLElement): UserMessageSegment[] {
  const segments: UserMessageSegment[] = []

  const visit = (node: Node) => {
    if (node.nodeType === Node.TEXT_NODE) {
      const text = node.textContent ?? ''
      if (text) segments.push({ type: 'text', text })
      return
    }

    if (!(node instanceof HTMLElement)) return

    if (node.hasAttribute('data-chip-ref')) {
      const segmentType = node.getAttribute('data-segment-type')
      if (segmentType === 'image') {
        const image = readInlineImageNode(node)
        if (image) segments.push(image)
        return
      }
      if (segmentType === 'attachment') {
        const attachment = readInlineAttachmentNode(node)
        if (attachment) segments.push(attachment)
        return
      }
      if (segmentType === 'project') {
        const path = node.getAttribute('data-project-path')
        if (!path) return
        segments.push({
          type: 'project',
          path,
          name: node.getAttribute('data-chip-name') || path.split(/[\\/]/).pop() || path,
        })
        return
      }
      if (segmentType === 'skill') {
        const id = node.getAttribute('data-skill-id')
        if (!id) return
        segments.push({
          type: 'skill',
          id,
          name: node.getAttribute('data-chip-name') || id,
        })
        return
      }
      if (segmentType === 'terminal') {
        const terminalId = node.getAttribute('data-terminal-id')
        if (!terminalId) return
        const projectRoot = node.getAttribute('data-project-root')
        segments.push({
          type: 'terminal',
          terminalId,
          name: node.getAttribute('data-chip-name') || terminalId,
          ...(projectRoot ? { projectRoot } : {}),
          ...readChipLineRange(node),
          ...(node.getAttribute('data-selected-text') ? { selectedText: node.getAttribute('data-selected-text')! } : {}),
        })
        return
      }
      if (segmentType === 'chat') {
        const sessionId = node.getAttribute('data-chat-id')
        if (!sessionId) return
        const avatar = node.getAttribute('data-agent-avatar')
        segments.push({
          type: 'chat',
          sessionId,
          name: node.getAttribute('data-chip-name') || sessionId,
          ...(avatar ? { avatar } : {}),
        })
        return
      }
      if (segmentType === 'team') {
        const roomId = node.getAttribute('data-team-id')
        if (!roomId) return
        const avatars = node.getAttribute('data-team-avatars')?.split(',').filter(Boolean) ?? []
        segments.push({
          type: 'team',
          roomId,
          name: node.getAttribute('data-chip-name') || roomId,
          ...(avatars.length ? { avatars } : {}),
        })
        return
      }
      const path = node.getAttribute('data-file-path')
      if (!path) return
      const kind = node.getAttribute('data-kind')
      segments.push({
        type: 'file',
        path,
        name: node.getAttribute('data-chip-name') || path.split(/[\\/]/).pop() || path,
        ...(kind === 'file' || kind === 'dir' ? { kind } : {}),
        ...readChipLineRange(node),
      })
      return
    }

    if (node.tagName === 'BR') {
      segments.push({ type: 'text', text: '\n' })
      return
    }

    for (const child of node.childNodes) visit(child)
  }

  for (const child of el.childNodes) visit(child)
  // Bullets only become markdown at the start of a line, never after a chip.
  let atLineStart = true
  return normalizeUserMessageSegments(segments).map((segment) => {
    if (segment.type !== 'text') {
      atLineStart = false
      return segment
    }
    const firstBreak = segment.text.indexOf('\n')
    const text = atLineStart
      ? bulletsToMarkdown(segment.text)
      : firstBreak < 0 ? segment.text : segment.text.slice(0, firstBreak) + bulletsToMarkdown(segment.text.slice(firstBreak))
    atLineStart = text.endsWith('\n')
    return text === segment.text ? segment : { ...segment, text }
  })
}

function readChipLineRange(node: HTMLElement): { lineRange: { startLine: number; endLine: number } } | Record<string, never> {
  const startLine = Number.parseInt(node.getAttribute('data-line-start') ?? '', 10)
  const endLine = Number.parseInt(node.getAttribute('data-line-end') ?? '', 10)
  if (!Number.isFinite(startLine) || !Number.isFinite(endLine) || startLine < 1 || endLine < startLine) return {}
  return { lineRange: { startLine, endLine } }
}

function hasChipRefs(el: HTMLElement | null): boolean {
  return Boolean(el?.querySelector('[data-chip-ref]'))
}

function restoreCaretAfterChipRemoval(root: HTMLElement, nextSibling: Node | null, childIndex: number) {
  const selection = window.getSelection()
  if (!selection) return

  const nextRange = document.createRange()
  if (nextSibling?.nodeType === Node.TEXT_NODE) {
    nextRange.setStart(nextSibling, 0)
  } else if (nextSibling?.parentNode === root) {
    nextRange.setStart(root, Array.from(root.childNodes).indexOf(nextSibling as ChildNode))
  } else {
    nextRange.setStart(root, getRootCaretOffsetAfterChipRemoval(childIndex, root.childNodes.length))
  }
  nextRange.collapse(true)
  selection.removeAllRanges()
  selection.addRange(nextRange)
}

function restoreCaretAfterChipRemovalStable(root: HTMLElement, nextSibling: Node | null, childIndex: number) {
  restoreCaretAfterChipRemoval(root, nextSibling, childIndex)
  requestAnimationFrame(() => {
    if (!root.isConnected) return
    restoreCaretAfterChipRemoval(root, nextSibling, childIndex)
  })
}

function buildEditableContent(
  el: HTMLElement,
  segments: UserMessageSegment[] | undefined,
  fallbackValue: string,
  onRemove: (refKey: string) => void,
) {
  el.innerHTML = ''

  const normalized = normalizeUserMessageSegments(segments)
  if (normalized.length === 0) {
    if (fallbackValue) el.appendChild(document.createTextNode(fallbackValue))
    return
  }

  for (const segment of normalized) {
    appendSegmentNode(el, segment, onRemove)
  }
}

function appendSegmentNode(
  parent: Node,
  segment: UserMessageSegment,
  onRemove: (refKey: string) => void,
) {
  if (segment.type === 'text') {
    parent.appendChild(document.createTextNode(segment.text))
    return
  }
  if (segment.type === 'file' || segment.type === 'project' || segment.type === 'terminal' || segment.type === 'skill' || segment.type === 'chat' || segment.type === 'team' || segment.type === 'image' || segment.type === 'attachment') {
    parent.appendChild(createChipNode(segment, onRemove))
    return
  }
}

function insertSegmentsAtCursor(
  el: HTMLElement,
  segments: UserMessageSegment[],
  onRemove: (refKey: string) => void,
) {
  const selection = window.getSelection()
  if (!selection || selection.rangeCount === 0 || !el.contains(selection.getRangeAt(0).commonAncestorContainer)) {
    for (const segment of segments) {
      appendSegmentNode(el, segment, onRemove)
    }
    moveCursorToEnd(el)
    return
  }

  const range = selection.getRangeAt(0)
  range.deleteContents()

  const fragment = document.createDocumentFragment()
  for (const segment of segments) {
    appendSegmentNode(fragment, segment, onRemove)
  }

  const lastNode = fragment.lastChild
  range.insertNode(fragment)

  if (!lastNode) return

  const nextRange = document.createRange()
  if (lastNode.nodeType === Node.TEXT_NODE) {
    nextRange.setStart(lastNode, lastNode.textContent?.length ?? 0)
  } else {
    nextRange.setStartAfter(lastNode)
  }
  nextRange.collapse(true)
  selection.removeAllRanges()
  selection.addRange(nextRange)
}

function insertTextAtCursor(el: HTMLElement, text: string, inactiveRange?: Range): Text | undefined {
  if (!text) return

  const selection = inactiveRange ? null : window.getSelection()
  const range = inactiveRange ?? (selection?.rangeCount ? selection.getRangeAt(0) : null)
  const textNode = document.createTextNode(text)
  if (!range || !el.contains(range.commonAncestorContainer)) {
    el.appendChild(textNode)
    if (selection) moveCursorToEnd(el)
    return textNode
  }

  range.deleteContents()
  range.insertNode(textNode)

  if (selection) {
    const nextRange = document.createRange()
    nextRange.setStart(textNode, textNode.length)
    nextRange.collapse(true)
    selection.removeAllRanges()
    selection.addRange(nextRange)
  }
  return textNode
}

/** Move cursor to the end of a contentEditable element. */
function moveCursorToEnd(el: HTMLElement) {
  const sel = window.getSelection()
  if (sel) {
    const range = document.createRange()
    range.selectNodeContents(el)
    range.collapse(false)
    sel.removeAllRanges()
    sel.addRange(range)
  }
}

function scrollCaretIntoView(el: HTMLElement) {
  window.requestAnimationFrame(() => {
    if (!el.isConnected) return
    const selection = window.getSelection()
    if (!selection || selection.rangeCount === 0) {
      el.scrollTop = el.scrollHeight
      return
    }
    const range = selection.getRangeAt(0)
    const ancestor = range.commonAncestorContainer
    if (ancestor !== el && !el.contains(ancestor)) return

    const rect = range.getClientRects()[0] ?? range.getBoundingClientRect()
    if (!rect || (rect.width === 0 && rect.height === 0)) {
      el.scrollTop = el.scrollHeight
      return
    }

    const containerRect = el.getBoundingClientRect()
    const padding = 8
    if (rect.bottom > containerRect.bottom - padding) {
      el.scrollTop += rect.bottom - containerRect.bottom + padding
    } else if (rect.top < containerRect.top + padding) {
      el.scrollTop -= containerRect.top + padding - rect.top
    }
  })
}

/** Remove empty text nodes and stale <br> tags so chips aren't offset. */
function cleanEmptyNodes(el: HTMLElement) {
  for (let i = el.childNodes.length - 1; i >= 0; i--) {
    const child = el.childNodes[i]
    if (child instanceof HTMLElement && child.tagName === 'BR') {
      child.remove()
    } else if (child.nodeType === Node.TEXT_NODE && !child.textContent) {
      child.remove()
    }
  }
}

function sanitizeEditableContent(el: HTMLElement) {
  for (let i = el.childNodes.length - 1; i >= 0; i--) {
    const child = el.childNodes[i]
    if (child.nodeType === Node.TEXT_NODE) continue
    if (!(child instanceof HTMLElement)) {
      child.remove()
      continue
    }
    if (child.hasAttribute('data-chip-ref') || child.tagName === 'BR') continue
    if (child.matches('button, a, input, textarea, select, svg, [role="button"]')
      || child.querySelector('button, a, input, textarea, select, svg, [role="button"]')) {
      child.remove()
      continue
    }
    child.replaceWith(document.createTextNode(child.textContent ?? ''))
  }
}

function appendSegmentNodes(
  el: HTMLElement,
  segments: UserMessageSegment[],
  onRemoveChip?: (refKey: string) => void,
) {
  cleanEmptyNodes(el)
  for (const segment of normalizeUserMessageSegments(segments)) {
    if (segment.type === 'text') {
      if (segment.text) el.appendChild(document.createTextNode(segment.text))
      continue
    }
    if (segment.type !== 'image' && segment.type !== 'attachment' && el.querySelector(`[data-chip-ref="${CSS.escape(getChipRefKey(segment))}"]`)) continue
    el.appendChild(createChipNode(segment, onRemoveChip))
    el.appendChild(document.createTextNode(' '))
  }
}

/** Workspace context shared by the send composer and queued-message editor. */
export type PromptInputContextProps = Pick<PromptInputProps,
  | 'availableFiles' | 'onSearchFiles' | 'availableSkills' | 'projectOpen'
  | 'projectName' | 'projectPath' | 'projectNodeId' | 'terminalChat' | 'projectId' | 'chatId'
>

export interface PromptInputHandle {
  /** Clear the confirmed submission, including its local attachment draft. */
  reset: () => void
  /** Replace the draft text while retaining inline attachments. */
  replaceDraftText: (text: string) => void
  /** Insert dictated text at the active or saved selection. */
  insertVoiceTranscript: (text: string) => void
  /** Insert a file chip into the input (used by project Send button). */
  insertChip: (file: ReferencedFile) => void
  /** Insert text and/or structured references into the composer. */
  insertSegments: (segments: UserMessageSegment[]) => void
  /** Read the current ordered text/file segments from the composer. */
  getSegments: () => UserMessageSegment[]
  /** Focus the editor and move the caret to the end. */
  focus: () => void
  /** Append an image or file as an inline chip at the end of the composer. */
  addAttachment: (attachment: import('@/hooks/useChat').ChatAttachment) => void
}

const attachmentDraftStore = new Map<string, ChatAttachment[]>()
const COMPACT_FOOTER_CONTROLS_WIDTH = 560

export function VoiceLevelMeter({
  levels = [],
  compact = false,
  testId,
}: {
  levels?: number[]
  compact?: boolean
  testId?: string
}) {
  const bars = levels.length > 0 ? levels : Array.from({ length: 28 }, () => 0.05)
  const meterHeight = compact ? 24 : 30

  return (
    <span
      data-testid={testId}
      className={cn(
        'relative flex min-w-0 shrink items-center justify-end gap-0.5 overflow-hidden',
        compact ? 'h-8 w-[116px] max-w-full' : 'h-10 w-[156px] max-w-full',
      )}
    >
      <span aria-hidden className="absolute inset-x-0 top-1/2 h-px bg-black/30 dark:bg-white/30" />
      {bars.map((level, index) => (
        <span
          key={index}
          className={cn(
            'relative block shrink-0 rounded-full bg-black/75 dark:bg-white/80',
            compact ? 'w-[2px]' : 'w-[3px]',
          )}
          style={{
            height: `${1 + Math.max(0, (level - 0.05) / 0.95) * meterHeight}px`,
            opacity: 0.18 + level * 0.82,
          }}
        />
      ))}
    </span>
  )
}

/* ------------------------------------------------------------------ */
/* Send button (primary action + options)                              */
/* ------------------------------------------------------------------ */

/** Everything the composer can do with its content while a session streams. */
type ComposerSendAction = 'steer' | 'queue' | 'thread' | 'ask-in-parallel' | 'side-question'

interface ComposerSendOption {
  id: ComposerSendAction
  /** Full sentence used as the primary button's aria-label and tooltip. */
  tooltip: string
  /** Short label shown inside the send-options menu. */
  name: string
  /** One-line explanation shown inside the send-options menu. */
  description: string
  /** Keycap hint rendered next to the menu entry. */
  shortcut?: readonly string[]
  icon: ReactNode
}

const COMPOSER_SEND_META: Record<ComposerSendAction, Omit<ComposerSendOption, 'id'>> = {
  steer: {
    tooltip: 'Steer the running agent',
    name: 'Steer',
    description: 'Send this into the response that is streaming right now',
    icon: <CornerDownLeft className="h-4 w-4" />,
  },
  queue: {
    tooltip: 'Add to queue',
    name: 'Queue',
    description: 'Send this as soon as the current response finishes',
    icon: <ListPlus className="h-4 w-4" />,
  },
  thread: {
    tooltip: 'Send as new thread',
    name: 'New thread',
    description: 'Move this message into its own thread',
    icon: <GitBranch className="h-4 w-4" />,
  },
  'side-question': {
    tooltip: 'Ask a side question',
    name: 'Ask a side question',
    description: 'Ask Jait about this snapshot without tools',
    icon: <MessagesSquare className="size-icon-md" />,
  },
  'ask-in-parallel': {
    tooltip: 'Ask in parallel',
    name: 'Ask in parallel',
    description: 'Fork the session and answer this as a side branch',
    icon: <GitFork className="h-4 w-4" />,
  },
}

/**
 * Send button for a streaming session: the primary action (steer by default)
 * plus a caret that opens the remaining send options, e.g. steer.
 */
function ComposerSendSplitButton({
  primary,
  options,
  onAction,
}: {
  primary: ComposerSendOption
  options: ComposerSendOption[]
  onAction: (action: ComposerSendAction) => void
}) {
  return (
    <TooltipProvider>
      <div className="flex shrink-0 items-stretch">
        <TooltipHint side="bottom" content={`${primary.tooltip} (Enter)`}>
          <Button
            type="button"
            size="icon"
            className={cn('shrink-0 rounded-lg', options.length > 0 && 'rounded-r-none')}
            aria-label={`${primary.tooltip} (Enter)`}
            onClick={() => onAction(primary.id)}
          >
            {primary.icon}
          </Button>
        </TooltipHint>
        {options.length > 0 && (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <TooltipHint side="bottom" content="More send options">
                <Button
                  type="button"
                  size="icon"
                  className="shrink-0 rounded-l-none border-l border-primary-foreground/20 px-0"
                  aria-label="More send options"
                >
                  <ChevronUp className="size-icon-md" />
                </Button>
              </TooltipHint>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" side="top" sideOffset={8} className="w-72">
                <DropdownMenuLabel className="text-xs font-medium text-muted-foreground">
                  While the agent is running
                </DropdownMenuLabel>
                {options.map((option) => (
                  <DropdownMenuItem
                    key={option.id}
                    className="items-start gap-2.5"
                    onSelect={() => onAction(option.id)}
                  >
                    <span className="mt-0.5 shrink-0 text-muted-foreground">{option.icon}</span>
                    <span className="min-w-0 flex-1">
                      <span className="flex items-center justify-between gap-2 text-sm font-medium">
                        <span className="truncate">{option.name}</span>
                        {option.shortcut && <Kbd keys={option.shortcut} />}
                      </span>
                      <span className="mt-0.5 block text-xs text-muted-foreground">{option.description}</span>
                    </span>
                  </DropdownMenuItem>
                ))}
              </DropdownMenuContent>
            </DropdownMenu>
        )}
      </div>
    </TooltipProvider>
  )
}

/* ------------------------------------------------------------------ */
/* Component                                                           */
/* ------------------------------------------------------------------ */

export const PromptInput = forwardRef<PromptInputHandle, PromptInputProps>(function PromptInput({
  variant = 'assistant',
  layout = variant === 'messenger' ? 'compact' : 'standard',
  messengerService,
  onFilesSelected,
  enterToSend,
  attachmentLabel = 'Attach files',
  attachmentAccept,
  contextLabel,
  maxPastedImageBytes,
  value,
  onChange,
  onSubmit,
  clearOnSubmit = true,
  submitLabel,
  onStop,
  onQueue,
  onSteer,
  onAskInParallel,
  onSideQuestion,
  onThreadSubmit,
  isLoading,
  submitLoading,
  submitDisabled,
  providerLoading,
  disabled,
  controlsDisabled,
  allowPersonalChatNode = true,
  draftChatNodeId,
  onDraftChatNodeChange,
  placeholder = 'Ask anything...',
  className,
  surfaceClassName = 'ui-inset-surface',
  footerLeadingContent,
  footerTrailingContent,
  actionMenu,
  voiceCall,
  onVoiceInput,
  voiceInputDisabled,
  voiceRecording,
  voiceLevels,
  voiceTranscribing,
  onVoiceStop,
  onVoiceCancel,
  onVoiceSend,
  mode,
  onModeChange,
  sendTarget,
  onSendTargetChange,
  showSendTargetSelector = true,
  defaultStreamingAction,
  provider,
  onProviderChange,
  responseStyle,
  onResponseStyleChange,
  providerRuntimeMode,
  runtimeSelectorDisabled,
  onProviderRuntimeModeChange,
  cliModel,
  onCliModelChange,
  reconcileProviderModelSelection,
  reasoningEffort,
  onReasoningEffortChange,
  repoRuntime,
  onMoveToGateway,
  sessionInfo,
  projectNodeId,
  terminalChat,
  projectId,
  projectName,
  projectPath,
  chatId,
  availableFiles = EMPTY_FILES,
  segments,
  onSearchFiles,
  projectOpen = false,
  mentionMembers,
  availableSkills = EMPTY_SKILLS,
  draftStateKey,
  initialAttachments,
  syncKey,
  merged,
}: PromptInputProps, ref) {
  const rootRef = useRef<HTMLDivElement>(null)
  const editableRef = useRef<HTMLDivElement>(null)
  const savedSelectionRef = useRef<Range | null>(null)
  const menuRef = useRef<HTMLDivElement>(null)
  const isMobile = useIsMobile()
  const sendOnEnter = enterToSend ?? !isMobile
  const compactLayout = layout === 'compact'
  const [emojiPickerOpen, setEmojiPickerOpen] = useState(false)
  const emojiToggleRef = useRef<HTMLButtonElement>(null)
  const [compactFooterControls, setCompactFooterControls] = useState(false)

  const [dragging, setDragging] = useState(false)
  const dragCounter = useRef(0)
  const [chatIdCopied, setChatIdCopied] = useState(false)
  const [isEmpty, setIsEmpty] = useState(isTextEmpty(value))
  const [imagePreview, setImagePreview] = useState<{ src: string; alt: string; returnFocus: HTMLElement } | null>(null)
  const [attachmentError, setAttachmentError] = useState<string | null>(null)
  const [readingAttachments, setReadingAttachments] = useState(0)
  const [attachments, setAttachments] = useState<ChatAttachment[]>(
    () => initialAttachments ?? (draftStateKey ? attachmentDraftStore.get(draftStateKey) ?? [] : []),
  )
  const fileInputRef = useRef<HTMLInputElement>(null)
  const draftSegmentsRef = useRef<UserMessageSegment[]>(normalizeUserMessageSegments(segments))
  const attachmentsRef = useRef(attachments)
  const previousDraftStateKeyRef = useRef(draftStateKey)
  const skipNextAttachmentPersistRef = useRef(false)
  const lastAppliedDraftSignatureRef = useRef<string | null>(null)

  // Undo/redo stack for the composer (prevents browser native undo corruption)
  const undoStackRef = useRef<UserMessageSegment[][]>([])
  const redoStackRef = useRef<UserMessageSegment[][]>([])
  const undoTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null)

  // @ mention state
  const [mentionOpen, setMentionOpen] = useState(false)
  const [mentionQuery, setMentionQuery] = useState('')
  const [mentionIndex, setMentionIndex] = useState(0)

  // `/` slash-command (skills) state
  const [slashOpen, setSlashOpen] = useState(false)
  const [slashQuery, setSlashQuery] = useState('')
  const [slashIndex, setSlashIndex] = useState(0)
  const slashMenuRef = useRef<HTMLDivElement>(null)

  // Keep a ref in sync so the onInput handler always reads the latest value
  const mentionOpenRef = useRef(false)
  useEffect(() => { mentionOpenRef.current = mentionOpen }, [mentionOpen])
  const slashOpenRef = useRef(false)
  useEffect(() => { slashOpenRef.current = slashOpen }, [slashOpen])
  const availableSkillsRef = useRef(availableSkills)
  useEffect(() => { availableSkillsRef.current = availableSkills }, [availableSkills])
  const availableFilesRef = useRef(availableFiles)
  useEffect(() => { availableFilesRef.current = availableFiles }, [availableFiles])
  const mentionMembersRef = useRef(mentionMembers)
  useEffect(() => { mentionMembersRef.current = mentionMembers }, [mentionMembers])
  const onChangeRef = useRef(onChange)
  useEffect(() => { onChangeRef.current = onChange }, [onChange])
  const onSearchFilesRef = useRef(onSearchFiles)
  useEffect(() => { onSearchFilesRef.current = onSearchFiles }, [onSearchFiles])
  const pushUndoRef = useRef<(immediate?: boolean) => void>(() => {})

  // Filtered skill list for the `/` slash menu (local, no async needed)
  const slashResults = useMemo(() => {
    const q = slashQuery.toLowerCase()
    return q
      ? availableSkills.filter((s) =>
          s.id.toLowerCase().includes(q) ||
          s.name.toLowerCase().includes(q) ||
          s.description.toLowerCase().includes(q))
      : availableSkills
  }, [availableSkills, slashQuery])

  // People-mode '@' results (team chat): supplied members instead of files.
  const memberMentionResults = useMemo(
    () => (mentionMembers ? filterTeamMentionMembers(mentionMembers, mentionQuery) : []),
    [mentionMembers, mentionQuery],
  )
  const memberMentionsEnabled = mentionMembers !== undefined

  // Async search results for @ mention
  const [searchResults, setSearchResults] = useState<ReferencedFile[]>([])
  const activeMentionCount = memberMentionsEnabled ? memberMentionResults.length : searchResults.length
  const [searchLoading, setSearchLoading] = useState(false)
  const searchAbort = useRef<AbortController | null>(null)
  const personalContext = Boolean(variant === 'assistant' && allowPersonalChatNode && provider && onProviderChange && onCliModelChange && !projectId && !projectPath && !repoRuntime)
  const personalChat = personalContext && Boolean(chatId)
  // Before the first message there is no session to store the device on, so
  // the parent holds the pick and hands it to session creation instead.
  const draftPersonalChat = personalContext && !chatId && Boolean(onDraftChatNodeChange)
  const showChatNodeSelector = personalChat || draftPersonalChat
  const personalNode = usePersonalChatNode(chatId, personalChat)
  const effectiveNodeId = personalChat ? personalNode.nodeId : (draftChatNodeId ?? 'gateway')
  const composerDisabled = Boolean(disabled) || personalNode.busy
  const controlsLocked = Boolean(controlsDisabled ?? disabled ?? false)
  const selectorsDisabled = controlsLocked || personalNode.busy
  const showProviderModelSelector = variant === 'assistant' && Boolean(provider && onProviderChange && onCliModelChange)
  const showResponseStyleSelector = variant === 'assistant' && Boolean(responseStyle && onResponseStyleChange)
  const showProviderRuntimeSelector = variant === 'assistant' && Boolean(provider && providerRuntimeMode && onProviderRuntimeModeChange)
  const showModeSelector = variant === 'assistant' && !providerLoading && Boolean(mode && onModeChange && sendTarget !== 'thread' && sendTarget !== 'swarm' && (!provider || provider === 'jait'))
  const providerControlsRef = useRef<HTMLDivElement>(null)
  const previousProviderRef = useRef(provider)
  const [providerPickerOpen, setProviderPickerOpen] = useState(false)
  useLayoutEffect(() => {
    // The picker stays open while choosing a model and can cover the controls.
    if (providerPickerOpen || providerLoading) return
    const previousProvider = previousProviderRef.current
    previousProviderRef.current = provider
    const controls = providerControlsRef.current
    if (!previousProvider || !provider || previousProvider === provider || !controls?.animate) return
    if (previousProvider === 'auto' || provider === 'auto') return

    const motionPreference = window.matchMedia('(prefers-reduced-motion: reduce)')
    if (motionPreference.matches) return

    const style = getComputedStyle(controls)
    const animation = controls.animate(
      [{ translate: '4px 0', opacity: 0.8 }, { translate: '0px 0', opacity: 1 }],
      {
        duration: Number.parseFloat(style.getPropertyValue('--motion-feedback')),
        easing: style.getPropertyValue('--motion-ease-out').trim(),
      },
    )
    const stopMotion = () => animation.cancel()
    motionPreference.addEventListener('change', stopMotion)
    return () => {
      motionPreference.removeEventListener('change', stopMotion)
      stopMotion()
    }
  }, [provider, providerLoading, providerPickerOpen])
  const shouldShowSendTargetSelector = variant === 'assistant' && showSendTargetSelector && Boolean(sendTarget && onSendTargetChange)
  const showAutoProvider = showProviderModelSelector && provider === 'auto' && (terminalChat || reconcileProviderModelSelection)
  const autoProviderLabel = showAutoProvider ? sessionInfo?.autoProviderLabel : undefined
  // Compact selectors use the same icon for Jait and Auto. Keep the current
  // selection visible in the existing space opposite the project name.
  const pairedLabel = terminalChat && compactFooterControls && showProviderModelSelector && !providerLoading
    ? provider === 'auto' ? 'Auto' : formatSessionChatSelectionLabel({
        provider: 'jait', model: cliModel ?? null, reasoningEffort: reasoningEffort ?? null,
      })
    : null
  const projectDisplayName = projectName?.trim() || projectPath?.trim() || null
  const hasFooterControls = shouldShowSendTargetSelector || showProviderModelSelector || showResponseStyleSelector || showProviderRuntimeSelector || showModeSelector || Boolean(footerLeadingContent)
  const hasFooterLeftContent = hasFooterControls
  const submitEmpty = (isEmpty && attachments.length === 0) || readingAttachments > 0
  const submitAction = resolvePromptSubmitAction({
    isLoading,
    sendTarget,
    hasQueueHandler: Boolean(onQueue),
    hasSteerHandler: Boolean(onSteer),
    hasThreadHandler: Boolean(onThreadSubmit),
    defaultAction: defaultStreamingAction,
  })
  const hasStreamingSendAction = Boolean(onSteer || onQueue || onThreadSubmit || onAskInParallel)
  const streamingSendPrimary = useMemo<ComposerSendOption>(() => {
    const id: ComposerSendAction =
      submitAction === 'steer' ? 'steer' : submitAction === 'thread' ? 'thread' : 'queue'
    return { id, ...COMPOSER_SEND_META[id] }
  }, [submitAction])
  const streamingSendOptions = useMemo<ComposerSendOption[]>(() => {
    const available: Record<ComposerSendAction, boolean> = {
      steer: Boolean(onSteer),
      queue: Boolean(onQueue),
      thread: Boolean(onThreadSubmit),
      'side-question': Boolean(onSideQuestion),
      'ask-in-parallel': Boolean(onAskInParallel),
    }
    const altAction = alternateStreamingAction(streamingSendPrimary.id === 'queue' ? 'queue' : 'steer')
    return (['queue', 'steer', 'thread', 'side-question', 'ask-in-parallel'] as ComposerSendAction[])
      .filter((id) => id !== streamingSendPrimary.id && available[id])
      .map((id) => ({
        id,
        ...COMPOSER_SEND_META[id],
        shortcut: id === altAction ? (['Alt', 'Enter'] as const) : undefined,
      }))
  }, [streamingSendPrimary.id, onSteer, onQueue, onThreadSubmit, onAskInParallel, onSideQuestion])

  useEffect(() => {
    const el = rootRef.current
    if (!el || typeof ResizeObserver === 'undefined') {
      setCompactFooterControls(false)
      return
    }

    const updateCompact = () => {
      setCompactFooterControls(el.clientWidth < COMPACT_FOOTER_CONTROLS_WIDTH)
    }

    updateCompact()
    const observer = new ResizeObserver(() => updateCompact())
    observer.observe(el)
    return () => observer.disconnect()
  }, [])

  // Track whether we're doing a controlled sync to avoid loops
  const isSyncing = useRef(false)

  useEffect(() => {
    attachmentsRef.current = attachments
  }, [attachments])

  useEffect(() => {
    const previousDraftStateKey = previousDraftStateKeyRef.current
    previousDraftStateKeyRef.current = draftStateKey
    const nextAttachments = initialAttachments ?? getAttachmentDraftForKey({
      store: attachmentDraftStore,
      draftStateKey,
      previousDraftStateKey,
      currentAttachments: attachmentsRef.current,
    })
    skipNextAttachmentPersistRef.current = true
    attachmentsRef.current = nextAttachments
    setAttachments(nextAttachments)
    lastAppliedDraftSignatureRef.current = null
    persistAttachmentDraft(attachmentDraftStore, draftStateKey, nextAttachments)
  }, [draftStateKey])

  useEffect(() => {
    if (skipNextAttachmentPersistRef.current) {
      skipNextAttachmentPersistRef.current = false
      return
    }
    persistAttachmentDraft(attachmentDraftStore, draftStateKey, attachments)
  }, [draftStateKey, attachments])

  const syncComposerSegments = useCallback((el: HTMLElement) => {
    const nextSegments = getComposerSegments(el)
    // Images and files both live in the editor now, so the editor is the source of truth.
    const nextAttachments = collectAttachments(undefined, nextSegments)
    const previous = attachmentsRef.current
    if (previous.length !== nextAttachments.length || previous.some((item, index) => item.name !== nextAttachments[index]?.name || item.data !== nextAttachments[index]?.data || item.mimeType !== nextAttachments[index]?.mimeType)) {
      attachmentsRef.current = nextAttachments
      setAttachments(nextAttachments)
    }
    return nextSegments
  }, [])

  /** Remove a chip from the editable DOM and update isEmpty. */
  const handleRemoveChip = useCallback((refKey: string) => {
    const el = editableRef.current
    if (!el) return
    pushUndoRef.current(true)
    el.querySelector(`[data-chip-ref="${CSS.escape(refKey)}"]`)?.remove()
    draftSegmentsRef.current = syncComposerSegments(el)
    isSyncing.current = true
    onChangeRef.current(getTextFromEditable(el))
    isSyncing.current = false
    setIsEmpty(isTextEmpty(getTextFromEditable(el)) && !hasChipRefs(el))
  }, [syncComposerSegments])

  const clearSubmittedAttachments = useCallback(() => {
    // Sending can remount this composer before its persistence effect runs.
    attachmentsRef.current = []
    setAttachments([])
    persistAttachmentDraft(attachmentDraftStore, draftStateKey, [])
  }, [draftStateKey])

  const resetComposer = useCallback(() => {
    clearSubmittedAttachments()
    if (undoTimerRef.current) { clearTimeout(undoTimerRef.current); undoTimerRef.current = null }
    const el = editableRef.current
    if (!el) return
    savedSelectionRef.current = null
    buildEditableContent(el, [], '', handleRemoveChip)
    draftSegmentsRef.current = []
    lastAppliedDraftSignatureRef.current = getPromptDraftSignature('', [])
    isSyncing.current = true
    onChangeRef.current('')
    isSyncing.current = false
    setIsEmpty(true)
    undoStackRef.current = []
    redoStackRef.current = []
  }, [handleRemoveChip, clearSubmittedAttachments])

  /** Push a snapshot onto the undo stack (debounced for typing). */
  const pushUndoSnapshot = useCallback((immediate?: boolean) => {
    const push = () => {
      const snap = [...draftSegmentsRef.current]
      const stack = undoStackRef.current
      // Avoid duplicate consecutive snapshots
      if (stack.length > 0 && JSON.stringify(stack[stack.length - 1]) === JSON.stringify(snap)) return
      stack.push(snap)
      if (stack.length > 100) stack.shift()
      redoStackRef.current = []
    }
    if (immediate) {
      if (undoTimerRef.current) { clearTimeout(undoTimerRef.current); undoTimerRef.current = null }
      push()
    } else {
      if (undoTimerRef.current) clearTimeout(undoTimerRef.current)
      undoTimerRef.current = setTimeout(push, 300)
    }
  }, [])

  useEffect(() => { pushUndoRef.current = pushUndoSnapshot }, [pushUndoSnapshot])

  /** Restore a segments snapshot into the editable. */
  const restoreSnapshot = useCallback((snap: UserMessageSegment[]) => {
    const el = editableRef.current
    if (!el) return
    isSyncing.current = true
    buildEditableContent(el, snap, '', handleRemoveChip)
    draftSegmentsRef.current = syncComposerSegments(el)
    const text = getTextFromEditable(el)
    onChangeRef.current(text)
    setIsEmpty(isTextEmpty(text) && !hasChipRefs(el))
    isSyncing.current = false
    moveCursorToEnd(el)
  }, [handleRemoveChip, syncComposerSegments])

  const applyDraft = useCallback((el: HTMLElement, text: string, nextSegments?: UserMessageSegment[]) => {
    isSyncing.current = true
    // Attachments are editor content, so a rebuild keeps any the segments do not already place.
    const restoredSegments = mergeAttachmentsIntoSegments(nextSegments?.length ? nextSegments : [{ type: 'text', text }], attachmentsRef.current)
    savedSelectionRef.current = null
    buildEditableContent(el, restoredSegments, text, handleRemoveChip)
    draftSegmentsRef.current = syncComposerSegments(el)
    setIsEmpty(isTextEmpty(text) && !hasChipRefs(el))
    isSyncing.current = false
  }, [handleRemoveChip, syncComposerSegments])

  const insertVoiceTranscript = useCallback((el: HTMLElement, transcript: string) => {
    pushUndoRef.current(true)
    const focused = document.activeElement === el
    const selection = focused ? window.getSelection() : null
    const selectedRange = selection?.rangeCount ? selection.getRangeAt(0) : savedSelectionRef.current
    const range = selectedRange && el.contains(selectedRange.commonAncestorContainer)
      ? selectedRange.cloneRange()
      : document.createRange()
    if (!el.contains(range.commonAncestorContainer)) {
      range.selectNodeContents(el)
      range.collapse(false)
    }

    const before = range.cloneRange()
    before.setStart(el, 0)
    const after = range.cloneRange()
    after.setEnd(el, el.childNodes.length)
    const prefix = /\S$/.test(before.toString()) ? ' ' : ''
    const suffix = /^\S/.test(after.toString()) ? ' ' : ''
    const inserted = insertTextAtCursor(el, prefix + transcript + suffix, range)
    if (inserted) {
      range.setStart(inserted, inserted.length)
      range.collapse(true)
      savedSelectionRef.current = range
      if (selection) {
        selection.removeAllRanges()
        selection.addRange(range)
        scrollCaretIntoView(el)
      }
    }
    draftSegmentsRef.current = syncComposerSegments(el)
    isSyncing.current = true
    onChangeRef.current(getTextFromEditable(el))
    isSyncing.current = false
    setIsEmpty(false)
  }, [syncComposerSegments])

  /** Expose imperative methods for parent components. */
  useImperativeHandle(ref, () => ({
    reset: resetComposer,
    replaceDraftText: text => {
      const el = editableRef.current
      if (!el) return
      applyDraft(el, text)
      onChangeRef.current(getTextFromEditable(el))
    },
    insertVoiceTranscript: (transcript) => {
      const el = editableRef.current
      if (el) insertVoiceTranscript(el, transcript)
    },
    insertChip: (file: ReferencedFile) => {
      const el = editableRef.current
      if (!el) return
      // Don't add duplicate
      if (el.querySelector(`[data-chip-ref="${CSS.escape(getChipRefKey(file))}"]`)) return
      pushUndoRef.current(true)
      cleanEmptyNodes(el)
      const chip = createChipNode(file, handleRemoveChip)
      el.appendChild(chip)
      el.appendChild(document.createTextNode(' '))
      draftSegmentsRef.current = syncComposerSegments(el)
      moveCursorToEnd(el)
      isSyncing.current = true
      onChangeRef.current(getTextFromEditable(el))
      isSyncing.current = false
      setIsEmpty(false)
    },
    insertSegments: (nextSegments: UserMessageSegment[]) => {
      const el = editableRef.current
      if (!el) return
      const normalized = normalizeUserMessageSegments(nextSegments)
      if (!normalized.length) return
      pushUndoRef.current(true)
      appendSegmentNodes(el, normalized, handleRemoveChip)
      draftSegmentsRef.current = syncComposerSegments(el)
      moveCursorToEnd(el)
      isSyncing.current = true
      onChangeRef.current(getTextFromEditable(el))
      isSyncing.current = false
      setIsEmpty(false)
    },
    getSegments: () => {
      // An editor change has already collected the segments before notifying its parent.
      if (isSyncing.current) return draftSegmentsRef.current
      const el = editableRef.current
      return el ? getComposerSegments(el) : normalizeUserMessageSegments(segments)
    },
    focus: () => {
      const el = editableRef.current
      if (!el) return
      el.focus()
      moveCursorToEnd(el)
    },
    addAttachment: (attachment) => {
      const el = editableRef.current
      if (!el) return
      pushUndoRef.current(true)
      const { name, mimeType, data } = attachment
      appendSegmentNode(el, mimeType.startsWith('image/')
        ? { type: 'image', name, mimeType, data }
        : { type: 'attachment', name, mimeType, data }, handleRemoveChip)
      draftSegmentsRef.current = syncComposerSegments(el)
      isSyncing.current = true
      onChangeRef.current(getTextFromEditable(el))
      isSyncing.current = false
      setIsEmpty(false)
    },
  }), [handleRemoveChip, segments, syncComposerSegments, resetComposer, applyDraft, insertVoiceTranscript])

  // Debounced search when mention query changes
  useEffect(() => {
    // People mode ('@' lists members): never run the file search.
    if (mentionMembersRef.current !== undefined) return
    if (!mentionOpen) {
      // Functional updater: skip re-render when already empty
      setSearchResults(prev => prev.length === 0 ? prev : EMPTY_FILES)
      return
    }

    // Cancel any in-flight search
    searchAbort.current?.abort()

    const alreadyReferenced = new Set(
      editableRef.current ? getChipPaths(editableRef.current) : []
    )

    // Read from ref so availableFiles isn't in the deps array
    const currentFiles = availableFilesRef.current

    // For empty query, show pre-loaded files (top-level from tree)
    if (!mentionQuery) {
      const quick = currentFiles
        .filter((f) => !alreadyReferenced.has(f.path))
        .slice(0, 15)
      setSearchResults(quick)
      setSearchLoading(false)
      return
    }

    // First show instant results from already-loaded list
    const instant = currentFiles
      .filter((f) => {
        if (alreadyReferenced.has(f.path)) return false
        const q = mentionQuery.toLowerCase()
        return f.name.toLowerCase().includes(q) || f.path.toLowerCase().includes(q)
      })
      .slice(0, 10)
    setSearchResults(instant)

    // Then do a lazy FS search if onSearchFiles is provided
    const searchFn = onSearchFilesRef.current
    if (!searchFn) {
      setSearchLoading(false)
      return
    }

    setSearchLoading(true)
    const controller = new AbortController()
    searchAbort.current = controller

    const timer = setTimeout(async () => {
      try {
        const results = await searchFn(mentionQuery, 15, controller.signal)
        if (controller.signal.aborted) return
        // Merge: FS results first, deduped, excluding already-referenced
        const seen = new Set<string>()
        const merged: ReferencedFile[] = []
        for (const r of results) {
          if (alreadyReferenced.has(r.path) || seen.has(r.path)) continue
          seen.add(r.path)
          merged.push(r)
        }
        // Add any from instant that weren't in FS results
        for (const r of instant) {
          if (!seen.has(r.path)) {
            seen.add(r.path)
            merged.push(r)
          }
        }
        setSearchResults(merged.slice(0, 15))
      } catch {
        // search cancelled or error — keep instant results
      } finally {
        if (!controller.signal.aborted) setSearchLoading(false)
      }
    }, 150) // 150ms debounce

    return () => {
      clearTimeout(timer)
      controller.abort()
    }
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mentionOpen, mentionQuery])

  // Sync external value → contentEditable (only when value changes externally, e.g. cleared on submit)
  useEffect(() => {
    const el = editableRef.current
    if (!el || isSyncing.current) return

    const localText = getTextFromEditable(el)
    const hasRenderedContent = localText.length > 0 || hasChipRefs(el)

    // Compare against the same plain text emitted by onChange. The segments
    // also include the browser's trailing <br> used to display a blank line.
    if (hasRenderedContent && !shouldSyncComposerDraft(
      lastAppliedDraftSignatureRef.current, value, segments, draftSegmentsRef.current, localText,
    )) {
      lastAppliedDraftSignatureRef.current = getPromptDraftSignature(value, segments)
      return
    }

    applyDraft(el, value, segments)
    lastAppliedDraftSignatureRef.current = getPromptDraftSignature(value, segments)
  }, [value, segments, syncKey, draftStateKey, applyDraft])

  // Close menu on outside click
  useEffect(() => {
    if (!mentionOpen) return
    const handler = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        setMentionOpen(false)
      }
    }
    document.addEventListener('mousedown', handler)
    return () => document.removeEventListener('mousedown', handler)
  }, [mentionOpen])

  useEffect(() => {
    setMentionIndex(0)
  }, [mentionQuery])

  useEffect(() => {
    if (!mentionOpen) return
    const frame = requestAnimationFrame(() => {
      menuRef.current?.querySelector('[data-active="true"]')?.scrollIntoView({ block: 'nearest' })
    })
    return () => cancelAnimationFrame(frame)
  }, [mentionOpen, mentionIndex, searchResults.length, memberMentionResults.length])

  useEffect(() => {
    setSlashIndex(0)
  }, [slashQuery])

  useEffect(() => {
    if (!slashOpen) return
    const frame = requestAnimationFrame(() => {
      slashMenuRef.current?.querySelector('[data-active="true"]')?.scrollIntoView({ block: 'nearest' })
    })
    return () => cancelAnimationFrame(frame)
  }, [slashOpen, slashIndex, slashResults.length])

  // Close slash menu on outside click
  useEffect(() => {
    if (!slashOpen) return
    const handler = (e: MouseEvent) => {
      if (slashMenuRef.current && !slashMenuRef.current.contains(e.target as Node)) {
        setSlashOpen(false)
      }
    }
    document.addEventListener('mousedown', handler)
    return () => document.removeEventListener('mousedown', handler)
  }, [slashOpen])

  /** Insert a file chip at the current cursor position and close the menu. */
  const insertMention = useCallback((file: ReferencedFile) => {
    const el = editableRef.current
    if (!el) return
    pushUndoSnapshot(true)

    // Remove the @query text
    const sel = window.getSelection()
    if (sel && sel.rangeCount > 0) {
      const range = sel.getRangeAt(0)
      // Walk backwards to find and remove the @query
      const textNode = range.startContainer
      if (textNode.nodeType === Node.TEXT_NODE && textNode.textContent) {
        const text = textNode.textContent
        const cursor = range.startOffset
        const atIdx = text.lastIndexOf('@', cursor - 1)
        if (atIdx >= 0) {
          textNode.textContent = text.slice(0, atIdx) + text.slice(cursor)
          // Insert chip at atIdx position
          const before = textNode.textContent.slice(0, atIdx)
          const after = textNode.textContent.slice(atIdx)
          textNode.textContent = before

          const chip = createChipNode(file, handleRemoveChip)
          const afterNode = document.createTextNode(after || ' ')

          const parent = textNode.parentNode!

          // Remove the text node if it's now empty to avoid phantom whitespace
          if (!before) {
            const ref = textNode.nextSibling
            parent.removeChild(textNode)
            if (ref) {
              parent.insertBefore(afterNode, ref)
              parent.insertBefore(chip, afterNode)
            } else {
              parent.appendChild(chip)
              parent.appendChild(afterNode)
            }
          } else if (textNode.nextSibling) {
            parent.insertBefore(afterNode, textNode.nextSibling)
            parent.insertBefore(chip, afterNode)
          } else {
            parent.appendChild(chip)
            parent.appendChild(afterNode)
          }

          // Move cursor after the space
          const newRange = document.createRange()
          newRange.setStart(afterNode, after ? 0 : 1)
          newRange.collapse(true)
          sel.removeAllRanges()
          sel.addRange(newRange)
        }
      }
    }

    setMentionOpen(false)
    setMentionQuery('')

    // Sync text value
    draftSegmentsRef.current = syncComposerSegments(el)
    isSyncing.current = true
    onChange(getTextFromEditable(el))
    isSyncing.current = false
  }, [onChange, pushUndoSnapshot, syncComposerSegments])

  /** Replace the typed '@query' with plain '@<member name> ' text. Team-chat
   *  rendering and routing both read the name from the message text, so a
   *  mention is deliberately text, not a chip. */
  const insertMemberMention = useCallback((member: PromptMentionMember) => {
    const el = editableRef.current
    if (!el) return
    pushUndoSnapshot(true)

    const sel = window.getSelection()
    if (sel && sel.rangeCount > 0) {
      const range = sel.getRangeAt(0)
      const textNode = range.startContainer
      if (textNode.nodeType === Node.TEXT_NODE && textNode.textContent != null) {
        const text = textNode.textContent
        const cursor = range.startOffset
        const atIdx = text.lastIndexOf('@', cursor - 1)
        if (atIdx >= 0) {
          const label = '@' + member.name.trim().replace(/^@+/, '')
          const before = text.slice(0, atIdx)
          const after = text.slice(cursor)
          const needsTrailingSpace = !after.startsWith(' ') && !after.startsWith('\n')
          const inserted = needsTrailingSpace ? label + ' ' : label
          textNode.textContent = before + inserted + after
          let caret = atIdx + inserted.length
          if (!needsTrailingSpace && after.startsWith(' ')) caret += 1
          const newRange = document.createRange()
          newRange.setStart(textNode, caret)
          newRange.collapse(true)
          sel.removeAllRanges()
          sel.addRange(newRange)
        }
      }
    }

    setMentionOpen(false)
    setMentionQuery('')
    draftSegmentsRef.current = syncComposerSegments(el)
    isSyncing.current = true
    onChange(getTextFromEditable(el))
    isSyncing.current = false
    setIsEmpty(false)
  }, [onChange, pushUndoSnapshot, syncComposerSegments])

  /** Replace the typed `/query` with a removable skill chip. */
  const insertSkill = useCallback((skill: PromptSkill) => {
    const el = editableRef.current
    if (!el) return
    pushUndoSnapshot(true)

    const skillRef: UserMessageSegment = { type: 'skill', id: skillSlug(skill.id), name: skill.name || skill.id }
    const sel = window.getSelection()
    if (sel && sel.rangeCount > 0) {
      const range = sel.getRangeAt(0)
      const textNode = range.startContainer
      if (textNode.nodeType === Node.TEXT_NODE && textNode.textContent != null) {
        const text = textNode.textContent
        const cursor = range.startOffset
        const slashIdx = text.lastIndexOf('/', cursor - 1)
        if (slashIdx >= 0) {
          const before = text.slice(0, slashIdx)
          const after = text.slice(cursor)
          textNode.textContent = before
          const afterNode = document.createTextNode(after.startsWith(' ') ? after : ` ${after}`)
          const chip = createChipNode(skillRef, handleRemoveChip)
          const parent = textNode.parentNode
          if (parent) {
            parent.insertBefore(chip, textNode.nextSibling)
            parent.insertBefore(afterNode, chip.nextSibling)
            const newRange = document.createRange()
            newRange.setStart(afterNode, Math.min(1, afterNode.textContent?.length ?? 0))
            newRange.collapse(true)
            sel.removeAllRanges()
            sel.addRange(newRange)
          }
        }
      }
    } else {
      appendSegmentNodes(el, [skillRef, { type: 'text', text: ' ' }], handleRemoveChip)
      moveCursorToEnd(el)
    }

    draftSegmentsRef.current = syncComposerSegments(el)
    isSyncing.current = true
    onChange(getTextFromEditable(el))
    isSyncing.current = false
    setIsEmpty(isTextEmpty(getTextFromEditable(el)) && !hasChipRefs(el))
    setSlashOpen(false)
    setSlashQuery('')
  }, [handleRemoveChip, onChange, pushUndoSnapshot, syncComposerSegments])

  /**
   * Line break inside the composer (Shift+Enter on desktop, or Enter on mobile).
   * On a list line it
   * continues the list; on an empty item it ends the list instead. Inserting
   * the `<br>` ourselves also keeps the browser from wrapping the new line in a
   * `<div>` that the sanitizer would flatten away.
   */
  const applyLineBreak = useCallback((): boolean => {
    const el = editableRef.current
    if (!el) return false
    const line = getLineBeforeCaret(el)
    if (line === null) return false
    pushUndoSnapshot(true)
    const action = resolveListLineBreak(line)
    if (action?.kind !== 'end' || !deleteBeforeCaret(action.markerLength)) {
      insertLineBreakAtCaret(action?.kind === 'continue' ? action.prefix : '')
    }
    draftSegmentsRef.current = syncComposerSegments(el)
    isSyncing.current = true
    onChange(getTextFromEditable(el))
    isSyncing.current = false
    setIsEmpty(isTextEmpty(getTextFromEditable(el)) && !hasChipRefs(el))
    scrollCaretIntoView(el)
    return true
  }, [onChange, pushUndoSnapshot, syncComposerSegments])
  const applyLineBreakRef = useRef(applyLineBreak)
  applyLineBreakRef.current = applyLineBreak

  // React's synthetic onBeforeInput never reports `insertParagraph`, which is
  // what Android keyboards send for their Enter key — listen natively.
  useEffect(() => {
    const el = editableRef.current
    if (!el) return
    const handleBeforeInput = (event: InputEvent) => {
      if (event.inputType !== 'insertParagraph' && event.inputType !== 'insertLineBreak') return
      if (applyLineBreakRef.current()) event.preventDefault()
    }
    el.addEventListener('beforeinput', handleBeforeInput)
    return () => el.removeEventListener('beforeinput', handleBeforeInput)
  }, [syncComposerSegments, variant]) // same mount lifecycle as the input listener below

  // Resolve only a complete UUID, and preserve edits made while the request is pending.
  const resolveChatId = useCallback((text: string, pastedNode?: Text) => {
    if (variant !== 'assistant' || !/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(text)) return
    void fetch(`${API_URL}/api/sessions/${encodeURIComponent(text)}`, {
      headers: { Authorization: `Bearer ${getAuthToken()}` },
      signal: AbortSignal.timeout(5000),
    }).then(async response => {
      if (!response.ok) return
      const session = await response.json() as { id?: string; name?: string; title?: string }
      // The user may have edited, removed, or sent the paste while we looked it up.
      const current = editableRef.current
      if (session.id !== text || !current?.isConnected) return
      const originalNodeIntact = !!pastedNode && current.contains(pastedNode) && pastedNode.data === text
      // The first draft update can rebuild the editable, replacing the text node.
      // Only recover it when the entire current draft still matches the paste.
      const equivalentDraft = !hasChipRefs(current) && getTextFromEditable(current) === text
      if (!originalNodeIntact && !equivalentDraft) return
      const selection = window.getSelection()
      const caretInPaste = selection?.isCollapsed && (selection.anchorNode === pastedNode || (equivalentDraft && current.contains(selection.anchorNode)))
      const chip = createChipNode({ type: 'chat', sessionId: text, name: session.name || session.title || text }, handleRemoveChip)
      if (originalNodeIntact && pastedNode) pastedNode.replaceWith(chip)
      else current.replaceChildren(chip)
      if (caretInPaste && selection) {
        const range = document.createRange()
        range.setStartAfter(chip)
        range.collapse(true)
        selection.removeAllRanges()
        selection.addRange(range)
      }
      draftSegmentsRef.current = syncComposerSegments(current)
      isSyncing.current = true
      onChange(getTextFromEditable(current))
      isSyncing.current = false
      setIsEmpty(false)
    }).catch(() => { /* Keep the pasted text if the lookup fails. */ })
  }, [variant, handleRemoveChip, onChange, syncComposerSegments])

  /** Handle input events on the contentEditable — uses a native listener
   *  because React's synthetic onInput doesn't fire reliably for contentEditable. */
  useEffect(() => {
    const el = editableRef.current
    if (!el) return

    const handleNativeInput = (event: Event) => {
      const inputEvent = event as InputEvent
      if (inputEvent.inputType?.startsWith('insert') && !inputEvent.isComposing) {
        const line = getLineBeforeCaret(el)
        if (line !== null && shouldAutoBullet(line)) replaceDashWithBullet()
      }
      isSyncing.current = true
      sanitizeEditableContent(el)
      const text = getTextFromEditable(el)
      draftSegmentsRef.current = syncComposerSegments(el)
      onChangeRef.current(text)
      setIsEmpty(isTextEmpty(text) && !hasChipRefs(el))
      isSyncing.current = false
      pushUndoRef.current()
      // Some mobile keyboards deliver a paste as a single insertText event.
      if (variant === 'assistant' && inputEvent.inputType?.startsWith('insert') && inputEvent.data) {
        const segments = parseUserMessageMarkdown(inputEvent.data)
        const selection = window.getSelection()
        const node = selection?.anchorNode
        const offset = selection?.anchorOffset ?? 0
        const insertedAtCaret = selection?.isCollapsed && node?.nodeType === Node.TEXT_NODE && el.contains(node)
          && (node.textContent ?? '').slice(offset - inputEvent.data.length, offset) === inputEvent.data
        const entireDraft = text === inputEvent.data && !hasChipRefs(el)
        if (segments.some(segment => segment.type === 'chat' || segment.type === 'team') && (insertedAtCaret || entireDraft)) {
          if (insertedAtCaret && selection && node) {
            const range = document.createRange()
            range.setStart(node, offset - inputEvent.data.length)
            range.setEnd(node, offset)
            selection.removeAllRanges()
            selection.addRange(range)
            insertSegmentsAtCursor(el, segments, handleRemoveChip)
          } else {
            el.replaceChildren()
            appendSegmentNodes(el, segments, handleRemoveChip)
            moveCursorToEnd(el)
          }
          draftSegmentsRef.current = syncComposerSegments(el)
          isSyncing.current = true
          onChangeRef.current(getTextFromEditable(el))
          isSyncing.current = false
          setIsEmpty(false)
          return
        }
        if (entireDraft) resolveChatId(inputEvent.data)
      }

      if (variant !== 'assistant') return

      // Detect @ trigger — resolve cursor into a text node
      const sel = window.getSelection()
      if (!sel || sel.rangeCount === 0) return
      const range = sel.getRangeAt(0)
      let node: Node = range.startContainer
      let cursor = range.startOffset

      // If the cursor is in an element node, resolve to the nearest text node
      if (node.nodeType !== Node.TEXT_NODE) {
        const childAtCursor = node.childNodes[cursor - 1] ?? node.childNodes[cursor]
        if (childAtCursor?.nodeType === Node.TEXT_NODE) {
          node = childAtCursor
          cursor = (childAtCursor as Text).length
        } else if (cursor > 0 && node.childNodes[cursor - 1]) {
          let walk: Node | null = node.childNodes[cursor - 1]!
          while (walk && walk.nodeType !== Node.TEXT_NODE && walk.lastChild) {
            walk = walk.lastChild
          }
          if (walk?.nodeType === Node.TEXT_NODE) {
            node = walk
            cursor = (walk as Text).length
          } else {
            return
          }
        } else {
          return
        }
      }

      const textContent = node.textContent ?? ''
      const isOpen = mentionOpenRef.current

      if (isOpen) {
        const atIdx = textContent.lastIndexOf('@', cursor - 1)
        if (atIdx < 0 || cursor <= atIdx) {
          setMentionOpen(false)
          return
        }
        const query = textContent.slice(atIdx + 1, cursor)
        const members = mentionMembersRef.current
        // People mode allows spaces so multi-word names ('@Captain St') stay
        // open while the words still narrow to a member; once the typed words
        // stop matching anyone, close so the rest is ordinary prose.
        const peopleModeNoMatch = members !== undefined && query.includes(' ')
          && filterTeamMentionMembers(members, query).length === 0
        if (query.includes('\n') || peopleModeNoMatch || (members === undefined && query.includes(' '))) {
          setMentionOpen(false)
        } else {
          setMentionQuery(query)
        }
      } else {
        if (cursor > 0 && textContent[cursor - 1] === '@') {
          const charBefore = cursor > 1 ? textContent[cursor - 2] : ' '
          if (charBefore === ' ' || charBefore === '\n' || charBefore === '\u00a0' || cursor === 1) {
            setMentionQuery('')
            setMentionOpen(true)
          }
        }
      }

      // `/` slash-command (skills) trigger \u2014 mirrors the `@` handling above
      const slashIsOpen = slashOpenRef.current
      if (slashIsOpen) {
        const slashIdx = textContent.lastIndexOf('/', cursor - 1)
        if (slashIdx < 0 || cursor <= slashIdx) {
          setSlashOpen(false)
        } else {
          const query = textContent.slice(slashIdx + 1, cursor)
          if (query.includes(' ') || query.includes('\n') || query.includes('/')) {
            setSlashOpen(false)
          } else {
            setSlashQuery(query)
          }
        }
      } else if (cursor > 0 && textContent[cursor - 1] === '/') {
        const charBefore = cursor > 1 ? textContent[cursor - 2] : ' '
        if (charBefore === ' ' || charBefore === '\n' || charBefore === '\u00a0' || cursor === 1) {
          if (availableSkillsRef.current.length > 0) {
            setMentionOpen(false)
            setSlashQuery('')
            setSlashOpen(true)
          }
        }
      }
    }

    el.addEventListener('input', handleNativeInput)
    return () => el.removeEventListener('input', handleNativeInput)
  }, [syncComposerSegments, variant, resolveChatId, handleRemoveChip]) // other dependencies are read from refs

  const handleSideCommand = useCallback((explicit = false) => {
    const el = editableRef.current
    if (!onSideQuestion || !el) return false
    const draft = getTextFromEditable(el).trim()
    const shortcut = /^\/btw(?:\s|$)/i.test(draft)
    if (!shortcut && !explicit) return false
    if (attachments.length || getComposerSegments(el).some(s => s.type !== 'text')) {
      setAttachmentError('Side questions accept plain text. Remove attachments and references first.')
      return true
    }
    setAttachmentError(null)
    onSideQuestion(shortcut ? draft.slice(4).trim() : draft, () => {
      if (previousDraftStateKeyRef.current !== draftStateKey || editableRef.current !== el) return
      if (attachmentsRef.current.length || getComposerSegments(el).some(s => s.type !== 'text')) return
      if (getTextFromEditable(el).trim() === draft) resetComposer()
    }, el)
    return true
  }, [attachments, draftStateKey, onSideQuestion, resetComposer])

  /**
   * Run one composer send action with the payload the caller already collected.
   * Returns false when no handler is wired for that action.
   */
  const runSendAction = useCallback((
    action: ComposerSendAction,
    payload: { chips: ReferencedFile[]; segments: UserMessageSegment[] },
  ) => {
    if (action === 'side-question') return handleSideCommand(true)
    if (handleSideCommand()) return true
    const handler =
      action === 'steer' ? onSteer
        : action === 'queue' ? onQueue
          : action === 'thread' ? onThreadSubmit
            : onAskInParallel
    if (!handler || readingAttachments > 0) return false
    const submittedAttachments = collectAttachments(undefined, payload.segments)
    clearSubmittedAttachments()
    handler(payload.chips, submittedAttachments, payload.segments)
    resetComposer()
    return true
  }, [handleSideCommand, onQueue, onSteer, onThreadSubmit, onAskInParallel, resetComposer, clearSubmittedAttachments, readingAttachments])

  /** Send whatever is in the composer right now through one streaming action. */
  const handleSendAction = useCallback((action: ComposerSendAction) => {
    const el = editableRef.current
    const chips = el ? getChipFiles(el) : []
    const nextSegments = el ? getComposerSegments(el) : normalizeUserMessageSegments(segments)
    runSendAction(action, { chips, segments: nextSegments })
  }, [runSendAction, segments])

  const submitDraft = useCallback(() => {
    if (handleSideCommand()) return
    const el = editableRef.current
    const chips = el ? getChipFiles(el) : []
    const nextSegments = el ? getComposerSegments(el) : normalizeUserMessageSegments(segments)
    const submittedAttachments = collectAttachments(undefined, nextSegments)
    if (clearOnSubmit) clearSubmittedAttachments()
    onSubmit(chips, submittedAttachments, nextSegments)
    if (clearOnSubmit) resetComposer()
  }, [handleSideCommand, clearOnSubmit, clearSubmittedAttachments, onSubmit, resetComposer, segments])

  const submitBlocked = submitLoading || submitDisabled
  const canSendDictation = !submitBlocked && !composerDisabled && readingAttachments === 0
    && (!isLoading || sendTarget === 'thread' || submitAction !== 'submit')
  const voiceSendState = { draftStateKey, sendTarget, canSendDictation, submitAction, submitDraft, handleSendAction }
  const voiceSendStateRef = useRef(voiceSendState)
  voiceSendStateRef.current = voiceSendState
  const handleVoiceFinish = useCallback(() => {
    const el = editableRef.current
    const { draftStateKey } = voiceSendStateRef.current
    if (!el || !onVoiceStop) return
    onVoiceStop(transcript => {
      if (editableRef.current === el && voiceSendStateRef.current.draftStateKey === draftStateKey) {
        insertVoiceTranscript(el, transcript)
      }
    })
  }, [onVoiceStop, insertVoiceTranscript])

  const handleVoiceSend = useCallback(() => {
    const el = editableRef.current
    const source = voiceSendStateRef.current
    if (!el || !source.canSendDictation || !onVoiceSend) return
    const draftSignature = getPromptDraftSignature(getTextFromEditable(el), getComposerSegments(el))
    onVoiceSend((transcript) => {
      const current = voiceSendStateRef.current
      if (editableRef.current !== el || source.draftStateKey !== current.draftStateKey) return
      const draftChanged = source.sendTarget !== current.sendTarget
        || getPromptDraftSignature(getTextFromEditable(el), getComposerSegments(el)) !== draftSignature
      insertVoiceTranscript(el, transcript)
      if (draftChanged || !current.canSendDictation) return
      if (current.submitAction === 'submit') current.submitDraft()
      else current.handleSendAction(current.submitAction)
    })
  }, [onVoiceSend, insertVoiceTranscript])

  const handleKeyDown = useCallback((e: React.KeyboardEvent<HTMLDivElement>) => {
    if (e.nativeEvent.isComposing) return
    // Escape must dismiss the suggestion menus even while a send is in flight;
    // the disabled-composer guard below used to swallow it and leave them open.
    if (e.key === 'Escape' && (mentionOpen || slashOpen)) {
      e.preventDefault()
      e.stopPropagation()
      setMentionOpen(false)
      setSlashOpen(false)
      return
    }
    if (composerDisabled) return
    if (!sendOnEnter && e.key === 'Enter') {
      if (applyLineBreak()) e.preventDefault()
      return
    }
    // Intercept undo/redo to prevent browser native undo corruption
    if ((e.ctrlKey || e.metaKey) && !e.altKey) {
      if (e.key === 'z' && !e.shiftKey) {
        e.preventDefault()
        const stack = undoStackRef.current
        if (stack.length === 0) return
        redoStackRef.current.push([...draftSegmentsRef.current])
        const snap = stack.pop()!
        restoreSnapshot(snap)
        return
      }
      if ((e.key === 'z' && e.shiftKey) || e.key === 'y') {
        e.preventDefault()
        const stack = redoStackRef.current
        if (stack.length === 0) return
        undoStackRef.current.push([...draftSegmentsRef.current])
        const snap = stack.pop()!
        restoreSnapshot(snap)
        return
      }
    }

    if (slashOpen && slashResults.length > 0) {
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        setSlashIndex((i) => Math.min(i + 1, slashResults.length - 1))
        return
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault()
        setSlashIndex((i) => Math.max(i - 1, 0))
        return
      }
      if (e.key === 'Enter' || e.key === 'Tab') {
        e.preventDefault()
        if (slashResults[slashIndex]) insertSkill(slashResults[slashIndex])
        return
      }
      if (e.key === 'Escape') {
        e.preventDefault()
        setSlashOpen(false)
        return
      }
    }
    if (mentionOpen) {
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        setMentionIndex((i) => Math.min(i + 1, Math.max(activeMentionCount - 1, 0)))
        return
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault()
        setMentionIndex((i) => Math.max(i - 1, 0))
        return
      }
      if (e.key === 'Enter' || e.key === 'Tab') {
        if (memberMentionsEnabled) {
          const member = memberMentionResults[mentionIndex]
          if (member) {
            e.preventDefault()
            insertMemberMention(member)
            return
          }
          // No member matches: fall through so Enter still sends as usual.
        } else {
          e.preventDefault()
          if (searchResults[mentionIndex]) insertMention(searchResults[mentionIndex])
          return
        }
      }
      if (e.key === 'Escape') {
        e.preventDefault()
        setMentionOpen(false)
        return
      }
    }
    if (e.key === 'Backspace') {
      const el = editableRef.current
      if (!el) return
      const sel = window.getSelection()
      if (!sel || sel.rangeCount === 0) return
      const range = sel.getRangeAt(0)
      if (!range.collapsed) return

      const { startContainer, startOffset } = range

      // Case 1: cursor is at the root, or at the start of a direct child after a chip
      if (startContainer === el || startContainer.parentNode === el) {
        const childIndex = startContainer === el ? startOffset : Array.from(el.childNodes).indexOf(startContainer as ChildNode)
        const shouldRemove = shouldRemovePreviousChipOnBackspace({
          startContainerIsRoot: startContainer === el,
          startContainerIsText: startContainer.nodeType === Node.TEXT_NODE,
          startOffset,
          childIndex,
        })
        if (shouldRemove) {
          const prev = el.childNodes[childIndex - 1]
          if (prev instanceof HTMLElement && prev.hasAttribute('data-chip-ref')) {
            e.preventDefault()
            const nextSibling = prev.nextSibling
            pushUndoSnapshot(true)
            prev.remove()
            restoreCaretAfterChipRemovalStable(el, nextSibling, childIndex)
            draftSegmentsRef.current = syncComposerSegments(el)
            isSyncing.current = true
            onChangeRef.current(getTextFromEditable(el))
            isSyncing.current = false
            setIsEmpty(isTextEmpty(getTextFromEditable(el)) && !hasChipRefs(el))
            return
          }
        }
      }

      // Case 2: cursor is at offset 0 of a text node — check if previous sibling is a chip
      if (startContainer.nodeType === Node.TEXT_NODE && startOffset === 0) {
        const prev = startContainer.previousSibling
        if (prev instanceof HTMLElement && prev.hasAttribute('data-chip-ref')) {
          e.preventDefault()
          const nextSibling = prev.nextSibling
          pushUndoSnapshot(true)
          prev.remove()
          restoreCaretAfterChipRemovalStable(el, nextSibling, Array.from(el.childNodes).indexOf(startContainer as ChildNode) + 1)
          draftSegmentsRef.current = syncComposerSegments(el)
          isSyncing.current = true
          onChangeRef.current(getTextFromEditable(el))
          isSyncing.current = false
          setIsEmpty(isTextEmpty(getTextFromEditable(el)) && !hasChipRefs(el))
          return
        }
      }
    }
    if (e.key === 'Enter' && e.shiftKey && !e.altKey && !e.ctrlKey && !e.metaKey) {
      if (applyLineBreak()) e.preventDefault()
      return
    }
    if (e.key === 'Enter' && !e.shiftKey) {
      if (submitBlocked) {
        e.preventDefault()
        return
      }
      if (voiceTranscribing || (onVoiceSend && voiceRecording)) {
        e.preventDefault()
        if (!voiceTranscribing) handleVoiceSend()
        return
      }
      if (readingAttachments > 0) {
        e.preventDefault()
        return
      }
      e.preventDefault()
      const el = editableRef.current
      const text = el ? getTextFromEditable(el).trim() : value.trim()
      const chips = el ? getChipFiles(el) : []
      const nextSegments = el ? getComposerSegments(el) : normalizeUserMessageSegments(segments)
      const hasStructuredRefs = nextSegments.some((segment) => segment.type !== 'text' && segment.type !== 'image')
      if (!(text || chips.length > 0 || hasStructuredRefs || attachments.length > 0)) return
      if (handleSideCommand()) return
      const action = resolvePromptSubmitAction({
        isLoading,
        sendTarget,
        hasQueueHandler: Boolean(onQueue),
        hasSteerHandler: Boolean(onSteer),
        hasThreadHandler: Boolean(onThreadSubmit),
        defaultAction: defaultStreamingAction,
      })
      if (isLoading && e.altKey) {
        // Alt+Enter is the secondary action: the opposite of the resolved default.
        const altAction = alternateStreamingAction(action === 'steer' ? 'steer' : 'queue')
        if (runSendAction(altAction, { chips, segments: nextSegments })) return
        // No handler for the alternate action — fall through to the default.
      }
      if (action === 'submit') {
        if (!isLoading || sendTarget === 'thread') {
          const submittedAttachments = collectAttachments(undefined, nextSegments)
          if (clearOnSubmit) clearSubmittedAttachments()
          onSubmit(chips, submittedAttachments, nextSegments)
          if (clearOnSubmit) resetComposer()
        }
        return
      }
      runSendAction(action, { chips, segments: nextSegments })
    }
  }, [handleSideCommand, composerDisabled, submitBlocked, sendOnEnter, mentionOpen, searchResults, mentionIndex, insertMention, memberMentionsEnabled, memberMentionResults, activeMentionCount, insertMemberMention, slashOpen, slashResults, slashIndex, insertSkill, value, isLoading, sendTarget, defaultStreamingAction, onQueue, onSteer, onThreadSubmit, onAskInParallel, onSubmit, clearOnSubmit, attachments, segments, resetComposer, clearSubmittedAttachments, restoreSnapshot, runSendAction, readingAttachments, syncComposerSegments, applyLineBreak, onVoiceSend, voiceRecording, voiceTranscribing, handleVoiceSend])

  const readFileAsAttachment = useCallback(async (file: File): Promise<ChatAttachment> => {
    const result = await readBlobDataUrl(file)
    return {
      name: file.name,
      mimeType: file.type || 'application/octet-stream',
      data: result.slice(result.indexOf(',') + 1),
      preview: file.type.startsWith('image/') ? result : undefined,
    }
  }, [])

  const addFilesAsAttachments = useCallback(async (files: FileList | File[], inline = false) => {
    if (composerDisabled) return
    // Meeting screenshots belong to the note, including clipboard images.
    if (variant === 'meeting' && !onFilesSelected) {
      setAttachmentError('Add screenshots while recording or reviewing the meeting.')
      return
    }
    if (onFilesSelected && (!inline || variant === 'meeting')) {
      setAttachmentError(null)
      onFilesSelected(Array.from(files))
      return
    }
    const el = editableRef.current
    if (!el) return
    pushUndoSnapshot(true)
    setAttachmentError(null)
    // Reserve the paste position before FileReader yields, even if the user keeps typing.
    const marker = document.createElement('span')
    marker.contentEditable = 'false'
    marker.dataset.chipRef = createInlineNodeRef('pending')
    marker.className = 'mx-1 inline-flex items-center gap-2 rounded border border-border px-2 text-xs text-muted-foreground'
    marker.setAttribute('role', 'status')
    marker.append(createLoadingIndicator(marker.ownerDocument), 'Loading attachment…')
    const selection = window.getSelection()
    const range = selection?.rangeCount ? selection.getRangeAt(0) : null
    if (range && el.contains(range.commonAncestorContainer)) {
      range.deleteContents()
      range.insertNode(marker)
      range.setStartAfter(marker)
      range.collapse(true)
      selection?.removeAllRanges()
      selection?.addRange(range)
    } else {
      el.appendChild(marker)
    }
    setReadingAttachments(count => count + 1)
    setIsEmpty(false)
    try {
      const results = await Promise.all(Array.from(files).map(readFileAsAttachment))
      if (!el.contains(marker)) return // Draft changed or placeholder was deleted.
      const names = new Set(collectAttachments(undefined, getComposerSegments(el)).map(item => item.name))
      const added = results.map((attachment) => {
        const original = attachment.name || 'attachment'
        const dot = original.lastIndexOf('.')
        const stem = dot > 0 ? original.slice(0, dot) : original
        const extension = dot > 0 ? original.slice(dot) : ''
        let name = original
        let suffix = 2
        while (names.has(name)) name = `${stem} (${suffix++})${extension}`
        names.add(name)
        return { ...attachment, name }
      })
      for (const attachment of added) {
        marker.before(attachment.mimeType.startsWith('image/')
          ? createInlineImageNode(attachment, handleRemoveChip)
          : createInlineAttachmentNode(attachment, handleRemoveChip))
      }
      marker.remove()
      draftSegmentsRef.current = syncComposerSegments(el)
      isSyncing.current = true
      onChangeRef.current(getTextFromEditable(el))
      isSyncing.current = false
      scrollCaretIntoView(el)
    } catch {
      if (el.contains(marker)) {
        marker.remove()
        setAttachmentError('Could not read the attachment. Try dropping it again or use the file picker.')
      }
    } finally {
      setReadingAttachments(count => count - 1)
      if (el.isConnected) setIsEmpty(isTextEmpty(getTextFromEditable(el)) && !hasChipRefs(el))
    }
  }, [readFileAsAttachment, handleRemoveChip, pushUndoSnapshot, syncComposerSegments, onFilesSelected, composerDisabled, variant])

  const handleCopy = useCallback((e: React.ClipboardEvent) => {
    const el = editableRef.current
    if (!el) return
    const sel = window.getSelection()
    if (!sel || sel.rangeCount === 0 || sel.isCollapsed) return

    // Build segments from the selected content
    const range = sel.getRangeAt(0)
    const fragment = range.cloneContents()
    const tempDiv = document.createElement('div')
    tempDiv.appendChild(fragment)

    const segments = getComposerSegments(tempDiv)

    if (segments.some(segment => segment.type !== 'text')) {
      e.preventDefault()
      e.clipboardData.setData('text/plain', serializeUserMessageSegmentsToMarkdown(segments))
      const structured = serializeUserMessageSegmentsForClipboard(segments)
      if (structured) e.clipboardData.setData(JAIT_REF_MIME, structured)
      // Native cut would only put the chip DOM on the clipboard, so paste would drop it.
      if (e.type === 'cut') document.execCommand('delete')
    }
  }, [])

  const handlePaste = useCallback((e: React.ClipboardEvent) => {
    const el = editableRef.current
    const items = e.clipboardData.items
    const imageFiles: File[] = []
    for (let i = 0; i < items.length; i++) {
      if (items[i]?.type.startsWith('image/')) {
        const file = items[i]?.getAsFile()
        if (file) imageFiles.push(file)
      }
    }
    if (imageFiles.length > 0) {
      e.preventDefault()
      if (maxPastedImageBytes !== undefined && imageFiles.some(file => file.size > maxPastedImageBytes)) {
        setAttachmentError(`Attachment exceeds ${maxPastedImageBytes / (1024 * 1024)} MB.`)
        return
      }
      void addFilesAsAttachments(imageFiles, true)
      return
    }
    if (!el) return
    const structured = variant !== 'assistant' ? [] : parseUserMessageClipboardPayload(e.clipboardData.getData(JAIT_REF_MIME))
    const pastedText = e.clipboardData.getData('text/plain')
    // Text-only clipboard payloads still need plain-text handling, including UUID lookup.
    const hasStructuredReferences = structured.some(segment => segment.type !== 'text')
    if (variant === 'assistant' && !hasStructuredReferences && isLongPaste(pastedText)) {
      e.preventDefault()
      pushUndoSnapshot(true)
      const pasted = createPastedTextAttachment(pastedText, collectAttachments(undefined, getComposerSegments(el)))
      insertSegmentsAtCursor(el, [{ type: 'attachment', name: pasted.name, mimeType: pasted.mimeType, data: pasted.data }], handleRemoveChip)
      draftSegmentsRef.current = syncComposerSegments(el)
      isSyncing.current = true
      onChange(getTextFromEditable(el))
      isSyncing.current = false
      setIsEmpty(false)
      scrollCaretIntoView(el)
      return
    }
    const markdownSegments = variant !== 'assistant' ? [] : hasStructuredReferences ? structured : parseUserMessageMarkdown(pastedText)
    if (markdownSegments.length > 0) {
      e.preventDefault()
      pushUndoSnapshot(true)
      insertSegmentsAtCursor(el, markdownSegments, handleRemoveChip)
      draftSegmentsRef.current = syncComposerSegments(el)
      isSyncing.current = true
      onChange(getTextFromEditable(el))
      isSyncing.current = false
      setIsEmpty(isTextEmpty(getTextFromEditable(el)) && !hasChipRefs(el))
      scrollCaretIntoView(el)
      return
    }
    e.preventDefault()
    const text = e.clipboardData.getData('text/plain')
    if (!text) return
    pushUndoSnapshot(true)
    const pastedNode = insertTextAtCursor(el, text)
    draftSegmentsRef.current = syncComposerSegments(el)
    const nextValue = getTextFromEditable(el)
    isSyncing.current = true
    onChange(nextValue)
    isSyncing.current = false
    setIsEmpty(isTextEmpty(nextValue) && !hasChipRefs(el))
    scrollCaretIntoView(el)

    resolveChatId(text, pastedNode)
  }, [variant, addFilesAsAttachments, handleRemoveChip, onChange, pushUndoSnapshot, syncComposerSegments, resolveChatId, maxPastedImageBytes])

  // Drag-and-drop handlers
  const onDragEnter = useCallback((e: React.DragEvent) => {
    e.preventDefault()
    e.stopPropagation()
    dragCounter.current++
    if (dragCounter.current === 1) setDragging(true)
  }, [])

  const onDragLeave = useCallback((e: React.DragEvent) => {
    e.preventDefault()
    e.stopPropagation()
    dragCounter.current--
    if (dragCounter.current === 0) setDragging(false)
  }, [])

  const onDragOver = useCallback((e: React.DragEvent) => {
    e.preventDefault()
    e.stopPropagation()
    e.dataTransfer.dropEffect = 'copy'
  }, [])

  // A drag cancelled with Escape or ended outside the composer can finish without
  // a matching dragleave, which would leave the composer stuck in its drop highlight.
  useEffect(() => {
    const resetDragState = () => {
      dragCounter.current = 0
      setDragging(false)
    }
    window.addEventListener('dragend', resetDragState)
    window.addEventListener('drop', resetDragState)
    return () => {
      window.removeEventListener('dragend', resetDragState)
      window.removeEventListener('drop', resetDragState)
    }
  }, [])

  const onDrop = useCallback((e: React.DragEvent) => {
    e.preventDefault()
    e.stopPropagation()
    dragCounter.current = 0
    setDragging(false)

    const el = editableRef.current
    if (!el) return

    const appendChip = (ref: PromptChipReference) => {
      if (el.querySelector(`[data-chip-ref="${CSS.escape(getChipRefKey(ref))}"]`)) return false
      const segment: UserMessageSegment = 'type' in ref
        ? ref
        : { type: 'file', path: ref.path, name: ref.name, ...(ref.kind ? { kind: ref.kind } : {}) }
      appendSegmentNodes(el, [segment], handleRemoveChip)
      draftSegmentsRef.current = syncComposerSegments(el)
      moveCursorToEnd(el)
      isSyncing.current = true
      onChange(getTextFromEditable(el))
      isSyncing.current = false
      setIsEmpty(false)
      return true
    }

    if (variant !== 'assistant') {
      if (e.dataTransfer.files?.length) void addFilesAsAttachments(e.dataTransfer.files)
      return
    }

    // Handle project tree file/folder drop
    const jaitFile = e.dataTransfer.getData('text/jait-file')
    if (jaitFile) {
      try {
        const file = JSON.parse(jaitFile) as ReferencedFile
        appendChip(file)
      } catch { /* invalid JSON */ }
      return
    }

    const jaitProject = e.dataTransfer.getData(JAIT_PROJECT_REF_MIME)
    if (jaitProject) {
      try {
        const project = JSON.parse(jaitProject) as UserProjectReference
        appendChip({ type: 'project', ...project })
      } catch { /* invalid JSON */ }
      return
    }

    const jaitTerminal = e.dataTransfer.getData(JAIT_TERMINAL_REF_MIME)
    if (jaitTerminal) {
      try {
        const terminal = JSON.parse(jaitTerminal) as UserTerminalReference
        appendChip({ type: 'terminal', ...terminal })
      } catch { /* invalid JSON */ }
      return
    }

    const jaitChat = e.dataTransfer.getData(JAIT_CHAT_REF_MIME)
    if (jaitChat) {
      try {
        const chat = JSON.parse(jaitChat) as UserChatReference
        appendChip({ type: 'chat', ...chat })
      } catch { /* invalid JSON */ }
      return
    }

    const jaitTeam = e.dataTransfer.getData(JAIT_TEAM_REF_MIME)
    if (jaitTeam) {
      try {
        const team = JSON.parse(jaitTeam) as UserTeamReference
        appendChip({ type: 'team', ...team })
      } catch { /* invalid JSON */ }
      return
    }

    // Handle native file/folder drops (e.g. from OS file explorer)
    // In Desktop 32+, File.path is no longer available with contextIsolation.
    // Use webUtils.getPathForFile() exposed via preload instead.
    const getPath = window.jaitDesktop?.getPathForFile
    if (e.dataTransfer.files?.length && getPath) {
      const nativeFiles = Array.from(e.dataTransfer.files)
      const images: File[] = []
      const items = e.dataTransfer.items
      let added = false
      cleanEmptyNodes(el)
      for (let i = 0; i < nativeFiles.length; i++) {
        const f = nativeFiles[i]
        if (!f) continue
        const filePath = getPath(f)
        if (!filePath) {
          // Some desktop webviews expose the dropped image but no native path.
          if (f.type.startsWith('image/') && f.size > 0) images.push(f)
          continue
        }
        const name = filePath.split(/[\\/]/).pop() ?? filePath
        const entry = items?.[i]?.webkitGetAsEntry?.()
        const kind: 'file' | 'dir' = entry?.isDirectory ? 'dir' : (f.type === '' && f.size === 0) ? 'dir' : 'file'
        added = appendChip({ path: filePath, name, kind }) || added
      }
      if (added) {
        pushUndoRef.current(true)
      }
      if (images.length) void addFilesAsAttachments(images)
    } else if (e.dataTransfer.files?.length) {
      // Web browser: read files as binary attachments. Directories dragged from
      // the OS have no filesystem path here, so they can't be referenced. They
      // surface as empty pseudo-files (size 0, no type) that would otherwise
      // become broken blank attachments — filter them out and upload real files.
      const uploadable = Array.from(e.dataTransfer.files).filter((f) => !(f.size === 0 && f.type === ''))
      if (uploadable.length) {
        void addFilesAsAttachments(uploadable)
      }
    }
  }, [variant, onChange, handleRemoveChip, addFilesAsAttachments, syncComposerSegments])

  useEffect(() => {
    const el = editableRef.current
    if (!el) return
    const updateChipSelection = () => {
      const selection = window.getSelection()
      const range = selection?.rangeCount && !selection.isCollapsed ? selection.getRangeAt(0) : null
      if (!range?.intersectsNode(el)) {
        el.querySelectorAll('[data-composer-selected]').forEach(chip => chip.removeAttribute('data-composer-selected'))
        return
      }
      el.querySelectorAll('[data-chip-ref]').forEach(chip => {
        chip.toggleAttribute('data-composer-selected', range.intersectsNode(chip))
      })
    }
    document.addEventListener('selectionchange', updateChipSelection)
    return () => document.removeEventListener('selectionchange', updateChipSelection)
  }, [])

  // Moving focus away from the editor can reset its selection.
  const saveComposerSelection = useCallback(() => {
    const el = editableRef.current
    const selection = window.getSelection()
    const range = selection?.rangeCount ? selection.getRangeAt(0) : null
    savedSelectionRef.current = range && el?.contains(range.commonAncestorContainer) ? range.cloneRange() : null
  }, [])

  const focusComposerAtSavedSelection = useCallback(() => {
    const el = editableRef.current
    if (!el) return
    const range = savedSelectionRef.current
    el.focus()
    const selection = window.getSelection()
    if (selection && range && el.contains(range.commonAncestorContainer)) {
      selection.removeAllRanges()
      selection.addRange(range)
    } else {
      moveCursorToEnd(el)
    }
  }, [])

  const insertEmoji = useCallback((emoji: string) => {
    const el = editableRef.current
    if (!el) return
    if (isMobile) {
      // Editing a detached range lets repeated picks advance the caret without
      // focusing the editor and bringing the system keyboard back.
      const range = savedSelectionRef.current ?? document.createRange()
      const node = insertTextAtCursor(el, emoji, range)
      if (node) {
        range.setStart(node, node.length)
        range.collapse(true)
        savedSelectionRef.current = range
      }
    } else {
      focusComposerAtSavedSelection()
      insertTextAtCursor(el, emoji)
    }
    draftSegmentsRef.current = syncComposerSegments(el)
    isSyncing.current = true
    const next = getTextFromEditable(el)
    onChangeRef.current(next)
    isSyncing.current = false
    setIsEmpty(isTextEmpty(next) && !hasChipRefs(el))
    pushUndoRef.current(true)
    if (!isMobile) scrollCaretIntoView(el)
  }, [focusComposerAtSavedSelection, isMobile, syncComposerSegments])

  const showKeyboard = isMobile && emojiPickerOpen
  const EmojiToggleIcon = showKeyboard ? Keyboard : Smile
  const emojiToggle = (
    <Button
      type="button"
      size="icon"
      variant="ghost"
      className="h-9 w-9 shrink-0 rounded-full text-muted-foreground hover:text-foreground [&_svg]:size-[22px]"
      disabled={composerDisabled}
      ref={emojiToggleRef}
      aria-label={showKeyboard ? 'Show keyboard' : 'Emoji'}
      aria-expanded={emojiPickerOpen}
      onClick={() => {
        if (showKeyboard) {
          setEmojiPickerOpen(false)
          focusComposerAtSavedSelection()
        } else {
          const editor = editableRef.current
          if (isMobile && editor && document.activeElement === editor) editor.blur()
          setEmojiPickerOpen(open => !open)
        }
      }}
    >
      <EmojiToggleIcon aria-hidden="true" />
    </Button>
  )
  const emojiButton = isMobile ? emojiToggle : (
    <Popover open={emojiPickerOpen} onOpenChange={setEmojiPickerOpen}>
      <PopoverAnchor asChild>
        {emojiToggle}
      </PopoverAnchor>
      <PopoverContent
        side="top"
        align="start"
        sideOffset={8}
        className="z-[80] w-[min(22rem,calc(100vw-1.5rem))] rounded-xl p-2 shadow-xl"
      >
        <EmojiPickerPanel className="h-[18rem]" actionLabel="Insert" service={messengerService} onSelect={insertEmoji} />
      </PopoverContent>
    </Popover>
  )

  const compactToolbar = hasFooterLeftContent && (variant === 'meeting' || (isMobile && compactFooterControls))
  const compactToolbarGap = 'gap-px'
  const matchSelectorSpacing = !compactLayout && compactToolbar && variant !== 'meeting'
  const canFinishDictation = voiceRecording && onVoiceStop
  const showDictate = onVoiceInput && !voiceRecording && !voiceTranscribing
  const hasTrailingControls = Boolean(footerTrailingContent || actionMenu)

  const CallIcon = voiceCall?.active ? PhoneOff : Phone
  const callButton = voiceCall && !voiceRecording && !voiceTranscribing && (
    <TooltipHint side="bottom" content={voiceCall.label}>
      <Button
        type="button"
        size="icon"
        variant={voiceCall.active ? 'destructive' : 'ghost'}
        className={cn(
          'shrink-0 rounded-lg',
          compactLayout && 'h-9 w-9 rounded-full [&_svg]:size-[22px] [@media(pointer:coarse)]:h-11 [@media(pointer:coarse)]:w-11',
          compactLayout && !voiceCall.active && 'text-muted-foreground hover:text-foreground',
        )}
        disabled={!voiceCall.active && (composerDisabled || voiceCall.disabled)}
        {...guideTarget('chat', 'call')}
        onClick={voiceCall.onClick}
        aria-label={voiceCall.label}
        aria-controls={voiceCall.active ? 'voice-call-panel' : undefined}
      >
        <CallIcon aria-hidden="true" />
      </Button>
    </TooltipHint>
  )

  const dictateButton = showDictate ? (
    <TooltipHint side="bottom" content={compactLayout || variant === 'meeting' ? 'Dictate with your configured speech-to-text provider' : 'Voice input'}>
      <Button
        type="button"
        size="icon"
        variant="ghost"
        className={cn('shrink-0 rounded-lg', compactLayout && 'h-9 w-9 rounded-full text-muted-foreground hover:text-foreground [&_svg]:size-[22px] [@media(pointer:coarse)]:h-11 [@media(pointer:coarse)]:w-11')}
        disabled={composerDisabled || voiceInputDisabled || voiceCall?.active}
        {...guideTarget('chat', 'voice')}
        onClick={() => onVoiceInput()}
        aria-label={compactLayout ? 'Dictate' : 'Voice input'}
      >
        <Mic aria-hidden="true" />
      </Button>
    </TooltipHint>
  ) : null

  const sendButtonClass = cn('shrink-0', compactLayout ? 'h-9 w-9 rounded-full [@media(pointer:coarse)]:h-11 [@media(pointer:coarse)]:w-11' : 'rounded-lg')

  const sending = isLoading && sendTarget !== 'thread'
  const stopGenerating = sending ? onStop : undefined
  const stopTranscription = voiceTranscribing ? onVoiceCancel : undefined
  const stopAction = stopTranscription ?? stopGenerating
  const stopLabel = stopTranscription ? 'Stop transcription' : 'Stop generating'
  const showVoiceSend = Boolean(onVoiceSend && voiceRecording && (canSendDictation || !stopGenerating))
  const alignDictationMicAndSend = !compactLayout && Boolean(onVoiceStop) && showVoiceSend && !stopAction && !hasTrailingControls
  const showStreamingSend = sending && !voiceTranscribing && !submitEmpty && hasStreamingSendAction
    && !submitBlocked && !composerDisabled && readingAttachments === 0
  const alignMicAndSend = Boolean(dictateButton) && !showStreamingSend && !hasTrailingControls
  const alignAttachmentAndSend = !dictateButton && !(voiceRecording && onVoiceStop)
    && !showVoiceSend && !showStreamingSend && !hasTrailingControls
  const attachButton = (variant !== 'meeting' || onFilesSelected) && (
    <TooltipHint side="bottom" content={attachmentLabel}>
      <Button
        type="button"
        size="icon"
        variant="ghost"
        className={cn('shrink-0 rounded-lg', compactLayout && 'h-9 w-9 rounded-full text-muted-foreground hover:text-foreground [&_svg]:size-[22px] [@media(pointer:coarse)]:h-11 [@media(pointer:coarse)]:w-11')}
        disabled={composerDisabled}
        {...guideTarget('chat', 'attach')}
        onClick={() => fileInputRef.current?.click()}
        aria-label={attachmentLabel}
      >
        {/* Balance the visible gaps while keeping the full button hit areas. */}
        <Paperclip className={cn(
          !compactLayout && alignAttachmentAndSend && !matchSelectorSpacing && '-translate-x-0.5',
        )} aria-hidden="true" />
      </Button>
    </TooltipHint>
  )

  const stopButton = stopAction ? (
    <TooltipHint side="bottom" content={stopLabel}>
      <Button
        type="button"
        size="icon"
        variant="outline"
        className={sendButtonClass}
        onClick={stopAction}
        aria-label={stopLabel}
      >
        <span className="relative inline-flex size-5 items-center justify-center" aria-hidden="true">
          <Loader2 className="absolute inset-0 !size-5 text-muted-foreground motion-safe:animate-spin" />
          <Square className="!size-2 fill-current" />
        </span>
      </Button>
    </TooltipHint>
  ) : null

  const sendRegion = stopTranscription ? stopButton : showVoiceSend ? (
    <TooltipHint side="bottom" content="Stop recording and send">
      <Button
        type="button"
        size="icon"
        className={sendButtonClass}
        disabled={!canSendDictation}
        aria-busy={submitLoading || undefined}
        aria-label="Stop recording and send"
        onClick={handleVoiceSend}
      >
        {submitLoading ? <LoadingIndicator /> : <ArrowUp className="h-4 w-4" aria-hidden="true" />}
      </Button>
    </TooltipHint>
  ) : sending ? (
    showStreamingSend ? (
      <ComposerSendSplitButton
        primary={streamingSendPrimary}
        options={streamingSendOptions}
        onAction={handleSendAction}
      />
    ) : stopButton ?? (
      <TooltipHint side="bottom" content="Sending">
        <Button type="button" size="icon" className={sendButtonClass} disabled aria-label="Sending">
          <Loader2 className="h-4 w-4 motion-safe:animate-spin" />
        </Button>
      </TooltipHint>
    )
  ) : (
    <TooltipHint side="bottom" content={submitLoading ? 'Loading chat' : undefined}>
      <Button
        type="button"
        size={submitLabel ? "sm" : "icon"}
        className={sendButtonClass}
        disabled={Boolean(submitBlocked) || submitEmpty || composerDisabled || voiceTranscribing}
        aria-label={submitLabel ?? "Send message"}
        aria-busy={submitLoading || undefined}
        onClick={submitDraft}
      >
        {submitLoading
          ? <LoadingIndicator />
          : submitLabel ?? <ArrowUp className="h-4 w-4" aria-hidden="true" />}
      </Button>
    </TooltipHint>
  )

  // In the compact layout, the mic stays in the trailing controls. When the draft is empty it takes
  // the send slot; send appears beside it once there is text, a chip reference, or an attachment.
  const showComposerMic = compactLayout && Boolean(onVoiceInput) && !voiceRecording && !voiceTranscribing && !isLoading
  const showComposerSend = submitLoading || !(showComposerMic && submitEmpty)

  const finishDictationButton = canFinishDictation && (
    <TooltipHint side="bottom" content="Finish dictation">
      <Button
        type="button"
        size="icon"
        variant="ghost"
        className={sendButtonClass}
        onClick={handleVoiceFinish}
        aria-label="Finish dictation"
      >
        <MicOff className={cn(
          // The slash reaches 3 units farther right than Mic in the 24-unit viewBox.
          matchSelectorSpacing && !actionMenu && '-translate-x-[12.5%]',
          !matchSelectorSpacing && alignDictationMicAndSend && '-translate-x-[12.5%]',
        )} aria-hidden="true" />
      </Button>
    </TooltipHint>
  )
  const secondaryStopButton = !stopTranscription && (showVoiceSend || showStreamingSend) && stopButton
  // On mobile, 34px buttons with a 1px gap put the icon centers 35px apart.
  // Keep the original center-to-edge distance before Send or Stop (17px half-width plus gap).
  const actionMenuGap = matchSelectorSpacing ? 'gap-3' : 'gap-[15px] sm:[@media(pointer:fine)]:gap-[13px]'
  const sendGap = matchSelectorSpacing
    ? (dictateButton || canFinishDictation ? 'gap-2.5' : 'gap-3')
    : alignMicAndSend || alignDictationMicAndSend || alignAttachmentAndSend
      ? 'gap-[15px] sm:[@media(pointer:fine)]:gap-[11px]' : 'gap-1.5'

  const controlsBeforeSend = (
    <>
      {finishDictationButton && (
        <div className="flex min-w-0 items-center gap-2">
          <VoiceLevelMeter
            levels={voiceLevels}
            compact={isMobile || compactLayout}
            testId="composer-inline-voice-meter"
          />
          {finishDictationButton}
        </div>
      )}
      <div role="status" className="sr-only">
        {voiceTranscribing && 'Transcribing...'}
      </div>
      {!compactLayout && footerTrailingContent}
      {!compactLayout && actionMenu}
      {!matchSelectorSpacing && secondaryStopButton}
      {compactLayout && attachButton}
      {compactLayout && callButton}
      {showComposerMic && dictateButton}
    </>
  )

  return (
    <div
      ref={rootRef}
      data-testid="chat-composer"
      data-chat-variant={variant}
      // Lets the surrounding composer frame (see `merged`) mirror the focus
      // border while a drag hovers the composer.
      data-drag-over={dragging ? 'true' : undefined}
      className={cn(
        'group relative z-10 flex flex-col',
        merged
          ? 'bg-transparent'
          : cn(
              compactLayout ? 'rounded-[26px]' : 'rounded-2xl',
              'border',
              surfaceClassName,
              getChatComposerActiveFrameClassName(),
            ),
        // Drag-over borrows the focus treatment so the composer visibly accepts the drop.
        !merged && dragging && 'border-primary/50 ring-2 ring-inset ring-primary/20',
        className,
      )}
      onDragEnter={onDragEnter}
      onDragLeave={onDragLeave}
      onDragOver={onDragOver}
      onDrop={onDrop}
    >
      {(showAutoProvider || pairedLabel) && (
        <p role="status" className={cn('pointer-events-none absolute left-4 top-2 z-10 truncate text-[10px] leading-none text-muted-foreground sm:left-5',
          projectDisplayName ? 'max-w-[44%]' : 'max-w-[calc(100%-2rem)]')}>
          {autoProviderLabel
            ? <><span className="font-semibold text-foreground/60">AUTO</span>{' · '}{autoProviderLabel}</>
            : pairedLabel}
        </p>
      )}
      {contextLabel && <div className="pointer-events-none absolute right-3 top-2 z-10 text-[10px] leading-none text-muted-foreground">
        {contextLabel}
      </div>}
      {projectDisplayName && (
        <TooltipHint side="bottom" content={projectPath?.trim() || projectDisplayName}>
        <div
          className={cn('absolute top-2 right-3 z-10 flex items-center gap-1 text-[10px] leading-none text-muted-foreground', (showAutoProvider || pairedLabel) && 'max-w-[44%]')}
        >
          <span className="block truncate max-w-[180px] pointer-events-none">
            <span className="font-semibold text-foreground/60">PROJECT</span>{' '}
            {projectDisplayName}
          </span>
          {chatId && (
            <TooltipHint side="bottom" content={`Copy chat reference: [chat:${chatId}]`}>
            <button
              type="button"
              aria-label="Copy chat reference"
              // The box hugs the icon exactly — no padding or extra hit ring. The
              // global `button[aria-label] { min-width: 2.5rem }` mobile rule would
              // blow this tiny inline icon up to 40px wide, so override min-width
              // to 0 to kill the dead space on either side of the icon.
              className="pointer-events-auto inline-flex shrink-0 items-center justify-center rounded p-0 !min-w-0 text-muted-foreground/40 opacity-0 transition-[color,background-color,opacity] hover:text-foreground hover:bg-muted/60 focus-visible:opacity-100 focus-visible:text-foreground group-hover:opacity-100 group-focus-within:opacity-100 max-md:opacity-100 max-md:text-muted-foreground/70"
              onClick={async (e) => {
                e.preventDefault()
                try {
                  await navigator.clipboard.writeText(serializeUserMessageSegmentsToMarkdown([{ type: 'chat', sessionId: chatId, name: chatId }]))
                  setChatIdCopied(true)
                  setTimeout(() => setChatIdCopied(false), 1200)
                } catch {
                  /* clipboard unavailable */
                }
              }}
            >
              {chatIdCopied ? <Check className="h-2.5 w-2.5 text-emerald-500" /> : <Copy className="h-2.5 w-2.5" />}
            </button>
            </TooltipHint>
          )}
        </div>
        </TooltipHint>
      )}
      {/* Hidden file input */}
      <input
        ref={fileInputRef}
        type="file"
        aria-label="Attach a file"
        disabled={composerDisabled}
        multiple
        accept={attachmentAccept ?? (variant === 'messenger' ? undefined : "image/*,.txt,.md,.ts,.tsx,.js,.jsx,.py,.json,.yaml,.yml,.toml,.css,.html,.xml,.csv,.log,.sh,.bat,.rs,.go,.java,.c,.cpp,.h,.hpp")}
        className="hidden"
        onChange={(e) => {
          if (e.target.files?.length) {
            void addFilesAsAttachments(e.target.files)
            e.target.value = ''
          }
        }}
      />
      {attachmentError && <p role="alert" className="px-3 pt-2 text-xs text-destructive">{attachmentError}</p>}
      {imagePreview && <Dialog open onOpenChange={open => { if (!open) setImagePreview(null) }}>
        <ImageViewerContent {...imagePreview} />
      </Dialog>}
      {/* Editable area with inline references, images and files */}
      <div
        className={cn(
          'relative',
          // 8px/12px here plus the 1px box border and the `px-2` editable keeps
          // the typed text on the transcript's 16px/20px gutter.
          compactLayout ? 'flex items-end gap-0.5 py-1 pl-1 pr-1.5' : 'px-2 pt-3 pb-1.5 sm:px-3',
        )}
      >
        {compactLayout && (
          <div className="flex shrink-0 items-center pb-0.5">
            {emojiButton}
          </div>
        )}
        <div className="relative min-w-0 flex-1">
          {isEmpty && (
            <div
              className={cn(
                'pointer-events-none absolute select-none text-muted-foreground leading-relaxed [font-size:0.9rem]',
                compactLayout ? 'top-2 left-1.5' : 'top-2 left-2',
              )}
            >
              {placeholder}
            </div>
          )}
          <div
            ref={editableRef}
            contentEditable={!composerDisabled}
            enterKeyHint={sendOnEnter ? 'send' : 'enter'}
            role="textbox"
            aria-label="Message"
            aria-disabled={composerDisabled}
            aria-multiline
            suppressContentEditableWarning
            onKeyDown={handleKeyDown}
            onClick={event => {
              const trigger = event.target instanceof Element ? event.target.closest<HTMLButtonElement>('button[data-image-preview]') : null
              const preview = trigger?.querySelector('img')
              if (!trigger || !preview?.naturalWidth) return
              event.stopPropagation()
              setImagePreview({ src: preview.src, alt: preview.alt || 'Image', returnFocus: trigger })
            }}
            onBlur={saveComposerSelection}
            onFocus={() => { if (isMobile) setEmojiPickerOpen(false) }}
            onPaste={handlePaste}
            onCopy={handleCopy}
            onCut={handleCopy}
            onDrop={(e) => { e.preventDefault() }}
            onDragStart={(e) => { e.preventDefault() }}
            onBeforeInput={(e) => {
              const inputType = (e.nativeEvent as InputEvent).inputType
              if (inputType === 'insertFromDrop' || inputType === 'insertHTML') e.preventDefault()
            }}
            className={cn(
              'overflow-y-auto leading-relaxed outline-none text-foreground [font-size:0.9rem]',
              compactLayout
                ? 'min-h-[36px] max-h-[140px] py-2 px-1.5'
                : 'min-h-[40px] max-h-[200px] py-2 px-2',
              'whitespace-pre-wrap break-words',
              '[&_[data-composer-selected]]:border-primary [&_[data-composer-selected]]:bg-primary/25 [&_[data-composer-selected]]:ring-1 [&_[data-composer-selected]]:ring-primary',
              messengerService && 'messenger-emoji-text',
              composerDisabled && 'cursor-not-allowed opacity-50',
            )}
            style={{ wordBreak: 'break-word' }}
          />
          <DelegatedTooltip containerRef={editableRef} side="bottom" />
        </div>
        {compactLayout && (
          <div className={cn(
            'flex shrink-0 items-center justify-end gap-0.5 pb-0.5',
            voiceRecording ? 'max-w-[70%]' : 'max-w-[60%]',
          )}>
            {controlsBeforeSend}
            {showComposerSend && sendRegion}
          </div>
        )}
      </div>

      {/* @ mention popup */}
      <Popover open={mentionOpen} onOpenChange={setMentionOpen}>
        <PopoverAnchor asChild>
          <span aria-hidden className="pointer-events-none absolute left-3 top-0 h-0 w-0" />
        </PopoverAnchor>
        <PopoverContent
          ref={menuRef}
          role="listbox"
          aria-label={memberMentionsEnabled ? 'Mention a team member' : 'File suggestions'}
          side="top"
          align="start"
          sideOffset={4}
          onOpenAutoFocus={(event) => event.preventDefault()}
          className="z-[80] w-72 max-h-52 overflow-y-auto rounded-lg p-1 shadow-lg"
        >
          {memberMentionsEnabled ? memberMentionResults.map((member, i) => (
            <button
              key={member.id}
              type="button"
              role="option"
              aria-selected={i === mentionIndex}
              data-active={i === mentionIndex}
              className={cn(
                'flex items-center gap-2 w-full text-left text-xs px-2 py-1.5 rounded-md transition-colors',
                i === mentionIndex ? 'bg-accent text-accent-foreground' : 'hover:bg-muted',
              )}
              onMouseDown={(e) => {
                e.preventDefault()
                insertMemberMention(member)
              }}
              onMouseEnter={() => setMentionIndex(i)}
            >
              <AgentAvatar avatar={member.avatar || 'Nova'} className="h-5 w-5 shrink-0" />
              <span className="truncate font-medium">{'@' + member.name.trim().replace(/^@+/, '')}</span>
              {member.role && <span className="truncate text-muted-foreground">{member.role}</span>}
            </button>
          )) : searchResults.map((file, i) => (
            <button
              key={file.path}
              type="button"
              role="option"
              aria-selected={i === mentionIndex}
              data-active={i === mentionIndex}
              className={cn(
                'flex items-center gap-2 w-full text-left text-xs px-2 py-1.5 rounded-md transition-colors',
                i === mentionIndex ? 'bg-accent text-accent-foreground' : 'hover:bg-muted',
              )}
              onMouseDown={(e) => {
                e.preventDefault()
                insertMention(file)
              }}
              onMouseEnter={() => setMentionIndex(i)}
            >
              {file.kind === 'dir'
                ? <FolderIcon name={file.name} className="h-3.5 w-3.5 shrink-0" />
                : <FileIcon filename={file.name} className="h-3.5 w-3.5 shrink-0" />}
              <span className="truncate">{file.path}</span>
            </button>
          ))}
          {!memberMentionsEnabled && searchLoading && (
            <div className="flex items-center gap-2 px-2 py-1.5 text-xs text-muted-foreground">
              <span className="h-3 w-3 animate-spin rounded-full border-2 border-current border-t-transparent" />
              Searching...
            </div>
          )}
          {!searchLoading && activeMentionCount === 0 && (
            <div className="text-xs text-muted-foreground px-2 py-1.5">
              {memberMentionsEnabled
                ? (mentionMembers?.length ? 'No matching team members' : 'No team members to mention')
                : (projectOpen ? 'No matching files or folders' : 'Open a project to mention files')}
            </div>
          )}
        </PopoverContent>
      </Popover>

      {/* `/` slash-command (skills) popup */}
      <Popover open={slashOpen} onOpenChange={setSlashOpen}>
        <PopoverAnchor asChild>
          <span aria-hidden className="pointer-events-none absolute left-3 top-0 h-0 w-0" />
        </PopoverAnchor>
        <PopoverContent
          ref={slashMenuRef}
          role="listbox"
          aria-label="Skill suggestions"
          side="top"
          align="start"
          sideOffset={4}
          onOpenAutoFocus={(event) => event.preventDefault()}
          className="z-[80] w-80 max-h-60 overflow-y-auto rounded-lg p-1 shadow-lg"
        >
          <div className="px-2 py-1 text-2xs font-medium uppercase tracking-wide text-muted-foreground/70">
            Skills
          </div>
          {slashResults.map((skill, i) => (
            <button
              key={skill.id}
              type="button"
              role="option"
              aria-selected={i === slashIndex}
              data-active={i === slashIndex}
              className={cn(
                'flex w-full flex-col items-start gap-0.5 rounded-md px-2 py-1.5 text-left transition-colors',
                i === slashIndex ? 'bg-accent text-accent-foreground' : 'hover:bg-muted',
              )}
              onMouseDown={(e) => {
                e.preventDefault()
                insertSkill(skill)
              }}
              onMouseEnter={() => setSlashIndex(i)}
            >
              <span className="flex w-full items-center gap-1.5 text-xs font-medium">
                <span className="text-muted-foreground">/</span>
                <span className="truncate">{skill.name}</span>
              </span>
              {skill.description && (
                <span className="line-clamp-1 text-2xs text-muted-foreground">{skill.description}</span>
              )}
            </button>
          ))}
          {slashResults.length === 0 && (
            <div className="px-2 py-1.5 text-xs text-muted-foreground">No matching skills</div>
          )}
        </PopoverContent>
      </Popover>

      {!compactLayout && (
        <div className={cn(
          'flex min-w-0 items-center pb-2.5 pt-0.5',
          compactToolbar ? 'px-2' : 'gap-2 px-3 sm:items-start',
        )}>
          {hasFooterLeftContent && (
            <div className="min-w-0 flex-1">
              {hasFooterControls && (
                <div className="min-w-0">
                  <div className="-mx-1 -my-1 min-w-0 overflow-x-auto px-1 py-1 scrollbar-none">
                    <div className={cn('flex min-w-max items-center',
                      // Fixed gap, left-aligned: spreading to fill the row would
                      // change every gap whenever a selector appears or goes away.
                      // Extra selectors scroll as a group.
                      compactToolbar ? cn('composer-mobile-selectors', compactToolbarGap) : 'gap-1 pr-1',
                    )}>
                      {footerLeadingContent}
                      {showResponseStyleSelector && (
                        <StyleSelector
                          value={responseStyle!}
                          onChange={onResponseStyleChange!}
                          disabled={selectorsDisabled}
                          compact={compactFooterControls}
                        />
                      )}
                      {showProviderModelSelector && showChatNodeSelector && (
                        <ChatNodeSelector nodeId={effectiveNodeId} onChange={personalChat ? personalNode.selectNode : onDraftChatNodeChange!} disabled={selectorsDisabled || isLoading || providerLoading} compact={compactFooterControls} error={personalChat ? personalNode.error : null} onRetry={personalNode.retry} />
                      )}
                      {(showProviderModelSelector || showProviderRuntimeSelector || showModeSelector) && (
                        <div ref={providerControlsRef} className={compactToolbar ? 'contents' : 'flex items-center gap-1'}>
                          {showProviderModelSelector && (
                            <ProviderModelSelector
                              provider={provider!}
                              model={cliModel ?? null}
                              onProviderChange={onProviderChange!}
                              onModelChange={onCliModelChange!}
                              onOpenChange={setProviderPickerOpen}
                              allowAuto={terminalChat || reconcileProviderModelSelection === true}
                              terminalChat={terminalChat}
                              reconcileSelection={reconcileProviderModelSelection}
                              disabled={selectorsDisabled}
                              loading={providerLoading}
                              compact={compactFooterControls}
                              repoRuntime={repoRuntime}
                              onMoveToGateway={onMoveToGateway}
                              sessionInfo={sessionInfo}
                              projectNodeId={showChatNodeSelector ? effectiveNodeId : projectNodeId}
                              projectId={projectId}
                              reasoningEffort={reasoningEffort}
                              onReasoningEffortChange={onReasoningEffortChange}
                              tooltipSide="bottom"
                              separateEffortControl
                            />
                          )}
                          {showProviderRuntimeSelector && (
                            <ProviderRuntimeSelector
                              provider={provider!}
                              value={providerRuntimeMode!}
                              terminalChat={terminalChat}
                              onChange={onProviderRuntimeModeChange!}
                              disabled={selectorsDisabled || providerLoading || runtimeSelectorDisabled}
                              compact={compactFooterControls}
                            />
                          )}
                          {showModeSelector && (
                            <ModeSelector mode={mode!} onChange={onModeChange!} disabled={selectorsDisabled} compact={compactFooterControls} />
                          )}
                        </div>
                      )}
                    </div>
                  </div>
                  {shouldShowSendTargetSelector && (
                    <div className="mt-1.5">
                      <SendTargetSelector
                        target={sendTarget!}
                        allowSwarm={!terminalChat}
                        onChange={onSendTargetChange!}
                        disabled={selectorsDisabled}
                        compact={compactFooterControls}
                      />
                    </div>
                  )}
                </div>
              )}
            </div>
          )}
          <div className={cn(
            'flex min-w-0 items-center',
            actionMenu ? actionMenuGap : sendGap,
            compactToolbar && 'max-w-full shrink-0',
            variant === 'meeting' && '[@media(pointer:fine)]:[&_button]:size-9',
            hasFooterLeftContent && !compactToolbar ? 'pl-1' : 'ml-auto',
          )}>
            <div className={cn(
              'flex min-w-0 items-center',
              matchSelectorSpacing || actionMenu ? compactToolbarGap : !alignMicAndSend && 'gap-1.5',
              actionMenu && '[&_button]:max-w-10',
              matchSelectorSpacing && 'composer-mobile-actions',
            )}>
              {matchSelectorSpacing && secondaryStopButton}
              {attachButton}
              {callButton}
              {dictateButton}
              {controlsBeforeSend}
            </div>
            {sendRegion}
          </div>
        </div>
      )}
      {compactLayout && showKeyboard && !composerDisabled && (
        <div
          role="region"
          aria-label="Emoji picker"
          className="border-t px-2 pt-2 pb-2"
          onKeyDown={event => {
            if (event.key !== 'Escape' || event.defaultPrevented) return
            event.preventDefault()
            setEmojiPickerOpen(false)
            emojiToggleRef.current?.focus()
          }}
        >
          <EmojiPickerPanel
            className="h-[min(19rem,38dvh)]"
            actionLabel="Insert"
            autoFocusSearch={false}
            service={messengerService}
            onSelect={insertEmoji}
          />
        </div>
      )}
    </div>
  )
})
