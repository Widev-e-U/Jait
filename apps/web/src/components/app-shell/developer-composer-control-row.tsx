import { Bug, ExternalLink, GitFork, MessageSquarePlus, PanelRightOpen } from 'lucide-react'

import { ManagerRepoPicker } from '@/components/manager/manager-thread-ui'
import { SendTargetSelector, type SendTarget } from '@/components/chat/send-target-selector'
import { ChatComposerSurface } from '@/components/chat/chat-composer-surface'
import { ProviderUsageBadge } from '@/components/chat/provider-usage-badge'
import { Button } from '@/components/ui/button'
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from '@/components/ui/dropdown-menu'
import type { AutomationRepository } from '@/lib/automation-repositories'
import { TooltipHint } from '@/components/ui/tooltip'

interface DeveloperComposerControlRowProps {
  activeSessionId: string | null
  provider: string
  model?: string | null
  compact: boolean
  disableSendTargetSelector: boolean
  allowSwarm?: boolean
  remainingPrompts: number | null
  showDebugPanel?: boolean
  onToggleDebug?: () => void
  repositories: AutomationRepository[]
  selectedThreadRepo: AutomationRepository | null
  sendTarget: SendTarget
  threadRepoPickerDisabled: boolean
  onAddRepository: () => void
  onSendTargetChange: (target: SendTarget) => void
  onStartNewChat: () => void
  onForkCurrentChat?: () => void
  onStartNewChatInTab?: () => void
  onStartNewChatInWindow?: () => void
  onSelectRepo: (repoId: string) => void
}

export function DeveloperComposerControlRow({
  activeSessionId,
  provider,
  model,
  compact,
  disableSendTargetSelector,
  allowSwarm,
  remainingPrompts,
  showDebugPanel = false,
  onToggleDebug,
  repositories,
  selectedThreadRepo,
  sendTarget,
  threadRepoPickerDisabled,
  onAddRepository,
  onSendTargetChange,
  onStartNewChat,
  onForkCurrentChat,
  onStartNewChatInTab,
  onStartNewChatInWindow,
  onSelectRepo,
}: DeveloperComposerControlRowProps) {
  const actionClass = `shrink-0 rounded-md px-2 text-xs text-muted-foreground hover:text-foreground ${compact ? 'h-10 min-w-10' : 'h-7'}`
  const threadToolbarRepoPicker = sendTarget === 'thread' ? (
    <ManagerRepoPicker
      repositories={repositories}
      selectedRepo={selectedThreadRepo}
      disabled={threadRepoPickerDisabled}
      compact={compact}
      className={compact ? 'w-full' : ''}
      tooltipSide="bottom"
      onSelect={onSelectRepo}
      onAddRepository={onAddRepository}
    />
  ) : null

  return (
    <>
      <ChatComposerSurface className={compact ? 'px-2' : 'px-3 sm:px-4'}>
      <div className={`${compact ? 'overflow-x-auto scrollbar-none' : 'overflow-x-auto px-1'}`}>
        <div className={`${compact ? 'flex w-full min-w-0 items-center justify-between gap-1' : 'grid min-w-max grid-cols-[1fr_auto_1fr] gap-3 whitespace-nowrap'} items-center`}>
          <div className={`${compact ? 'flex items-center empty:hidden' + (sendTarget === 'thread' ? ' min-w-0' : '') : 'flex min-w-0 flex-1 items-center gap-2'}`}>
            {sendTarget === 'thread' ? (
              threadToolbarRepoPicker
            ) : (
              <ProviderUsageBadge provider={provider} model={model} compact={compact} />
            )}
          </div>
          {!compact && (
            <div className="justify-self-center">
              <SendTargetSelector
                target={sendTarget}
                allowSwarm={allowSwarm}
                onChange={onSendTargetChange}
                disabled={disableSendTargetSelector}
              />
            </div>
          )}
          <div className={`${compact ? 'contents' : 'flex shrink-0 items-center justify-self-end gap-2'}`}>
            {onToggleDebug && (
              <TooltipHint side="top" content="Trajectory">
                <Button
                  type="button"
                  variant={showDebugPanel ? 'secondary' : 'ghost'}
                  size="sm"
                  aria-label="Trajectory"
                  aria-pressed={showDebugPanel}
                  disabled={!activeSessionId}
                  onClick={onToggleDebug}
                  className={actionClass}
                >
                  <Bug className="h-3.5 w-3.5" />
                  {!compact && 'Trajectory'}
                </Button>
              </TooltipHint>
            )}
            {sendTarget !== 'thread' && (
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    className={actionClass}
                  >
                    <MessageSquarePlus className="h-3.5 w-3.5" />
                    <span className={compact ? 'max-[359px]:sr-only' : undefined}>New chat</span>
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="w-48">
                  <DropdownMenuItem onSelect={onStartNewChat} className="gap-2 text-xs">
                    <MessageSquarePlus className="h-3.5 w-3.5" />
                    Open here
                  </DropdownMenuItem>
                  <DropdownMenuItem onSelect={onForkCurrentChat} className="gap-2 text-xs" disabled={!onForkCurrentChat}>
                    <GitFork className="h-3.5 w-3.5" />
                    Fork current chat
                  </DropdownMenuItem>
                  {onStartNewChatInTab && (
                    <DropdownMenuItem onSelect={onStartNewChatInTab} className="gap-2 text-xs">
                      <PanelRightOpen className="h-3.5 w-3.5" />
                      Open in new tab
                    </DropdownMenuItem>
                  )}
                  {onStartNewChatInWindow && (
                    <DropdownMenuItem onSelect={onStartNewChatInWindow} className="gap-2 text-xs">
                      <ExternalLink className="h-3.5 w-3.5" />
                      Open in new window
                    </DropdownMenuItem>
                  )}
                </DropdownMenuContent>
              </DropdownMenu>
            )}
            {compact && (
              <div className="shrink-0">
                <SendTargetSelector
                  target={sendTarget}
                  allowSwarm={allowSwarm}
                  onChange={onSendTargetChange}
                  disabled={disableSendTargetSelector}
                  compact
                />
              </div>
            )}
          </div>
        </div>
      </div>
      </ChatComposerSurface>
      {!compact && remainingPrompts !== null && (
        <div className="flex items-center justify-between px-2 text-xs text-muted-foreground">
          <span className="ml-auto">{remainingPrompts} remaining</span>
        </div>
      )}
    </>
  )
}
