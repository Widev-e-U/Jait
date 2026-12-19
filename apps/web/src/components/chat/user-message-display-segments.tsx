import { BookOpen, Folder, MessageSquare, MessagesSquare } from 'lucide-react'
import { AgentAvatar } from '@/components/manager/agent-avatar'
import { FileIcon } from '@/components/icons/file-icons'
import { MessageText } from '@/components/ui/message-text'
import { TooltipHint } from '@/components/ui/tooltip'
import { formatLineRange, type UserImageAttachment, type UserMessageSegment } from '@/lib/user-message-segments'
import { UserMessageImageReference } from './user-message-images'

export function UserMessageDisplaySegments({ segments, userImages = [] }: {
  segments: UserMessageSegment[]
  userImages?: UserImageAttachment[]
}) {
  return segments.map((segment, index) => (
    <span key={`segment-${index}`} data-user-segment={index} className="contents">{
    segment.type === 'text' ? (
      <span key={`text-${index}`}><MessageText>{segment.text}</MessageText></span>
    ) : segment.type === 'image' ? (
      <UserMessageImageReference key={`image-${index}`} image={segment} number={userImages.findIndex(image => image.name === segment.name && image.mimeType === segment.mimeType && image.data === segment.data) + 1} />
    ) : segment.type === 'file' ? (
      <TooltipHint key={`${segment.path}-${index}`} content={segment.path}>
      <span
        className="mx-[2px] inline-flex items-center gap-1.5 rounded-md border border-border/70 bg-muted/45 px-2 py-1 text-xs font-medium leading-normal text-foreground align-middle select-none"
      >
        <FileIcon filename={segment.name} className="h-3.5 w-3.5 shrink-0" />
        <span className="max-w-[180px] truncate">{segment.lineRange ? `${segment.name}:${formatLineRange(segment.lineRange).replace(/^lines? /, '')}` : segment.name}</span>
      </span>
      </TooltipHint>
    ) : segment.type === 'project' ? (
      <TooltipHint key={`${segment.path}-${index}`} content={segment.path}>
      <span
        className="mx-[2px] inline-flex items-center gap-1.5 rounded-md border border-border/70 bg-muted/45 px-2 py-1 text-xs font-medium leading-normal text-foreground align-middle select-none"
      >
        <Folder className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
        <span className="max-w-[180px] truncate">{segment.name}</span>
      </span>
      </TooltipHint>
    ) : segment.type === 'terminal' ? (
      <TooltipHint key={`${segment.terminalId}-${index}`} content={segment.projectRoot ? `${segment.terminalId} · ${segment.projectRoot}` : segment.terminalId}>
      <span
        className="mx-[2px] inline-flex items-center gap-1.5 rounded-md border border-border/70 bg-muted/45 px-2 py-1 text-xs font-medium leading-normal text-foreground align-middle select-none"
      >
        <span className="inline-flex h-3.5 w-3.5 items-center justify-center rounded-sm bg-muted-foreground/15 text-2xs font-bold uppercase text-muted-foreground">T</span>
        <span className="max-w-[180px] truncate">{segment.lineRange ? `${segment.name}:${formatLineRange(segment.lineRange).replace(/^lines? /, '')}` : segment.name}</span>
      </span>
      </TooltipHint>
    ) : segment.type === 'skill' ? (
      <TooltipHint key={`${segment.id}-${index}`} content={'/' + segment.id}>
      <span
        className="mx-[2px] inline-flex items-center gap-1.5 rounded-md border border-border/70 bg-muted/45 px-2 py-1 text-xs font-medium leading-normal text-foreground align-middle select-none"
      >
        <BookOpen className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
        <span className="max-w-[180px] truncate">/{segment.name}</span>
      </span>
      </TooltipHint>
    ) : segment.type === 'team' ? (
      <TooltipHint key={`team-${segment.roomId}-${index}`} content={`Team chat: ${segment.roomId}`}>
      <span
        className="mx-[2px] inline-flex items-center gap-1.5 rounded-md border border-border/70 bg-muted/45 px-2 py-1 text-xs font-medium leading-normal text-foreground align-middle select-none"
      >
        {segment.avatars?.length ? (
          <span className="inline-flex shrink-0">
            {segment.avatars.slice(0, 4).map((avatar, avatarIndex) => (
              <span key={avatarIndex} className={avatarIndex ? '-ml-2 inline-block shrink-0' : 'inline-block shrink-0'}>
                <AgentAvatar avatar={avatar} className="h-5 w-5 shrink-0" stateBadge={false} />
              </span>
            ))}
          </span>
        ) : (
          <MessagesSquare className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
        )}
        <span className="max-w-[180px] truncate">{segment.name}</span>
      </span>
      </TooltipHint>
    ) : segment.type === 'chat' ? (
      <TooltipHint key={`chat-${segment.sessionId}-${index}`} content={`Chat: ${segment.sessionId}`}>
      <span
        className="mx-[2px] inline-flex items-center gap-1.5 rounded-md border border-border/70 bg-muted/45 px-2 py-1 text-xs font-medium leading-normal text-foreground align-middle select-none"
      >
        {segment.avatar ? (
          <AgentAvatar avatar={segment.avatar} className="h-5 w-5 shrink-0" stateBadge={false} />
        ) : (
          <MessageSquare className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
        )}
        <span className="max-w-[180px] truncate">{segment.name}</span>
      </span>
      </TooltipHint>
    ) : null
    }</span>
  ))
}
