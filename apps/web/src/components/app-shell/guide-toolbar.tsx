import { GuideGrip } from './guide-grip'
import { Select, SelectTrigger, SelectValue, SelectContent, SelectItem } from '@/components/ui/select'
import { ArrowLeft, Crosshair, MessageSquare, Minimize2, Pin, PinOff } from 'lucide-react'
import { JAIT_PAGES } from '@jait/shared'
import { Button } from '@/components/ui/button'
import { TooltipHint } from '@/components/ui/tooltip'
import { APP_VIEWS, type AppView } from '@/lib/app-view'

interface GuideToolbarProps {
  page: AppView
  paired: boolean
  paused: boolean
  pinned: boolean
  mini: boolean
  hint: string
  onNavigate: (view: AppView) => void
  onDragStart: () => void
  onPin: () => void
  onMinimize: () => void
  onPause: () => void
  onClose: () => void
}

export function GuideToolbar({
  page, paired, paused, pinned, mini, hint, onNavigate, onDragStart, onPin, onMinimize, onPause, onClose,
}: GuideToolbarProps) {
  const floating = page !== 'chat'
  const SizeIcon = mini ? MessageSquare : Minimize2
  const PinIcon = pinned ? PinOff : Pin
  return (
    <div className="guide-bar" data-floating={floating} role="group" aria-label="Jait guidance">
      <div className="guide-controls">
        <GuideGrip key={String(floating)} pinned={pinned} onStart={onDragStart} />
        <Select value={page} onValueChange={value => {
          const view = APP_VIEWS.find(id => id === value)
          if (view) onNavigate(view)
        }}>
          <SelectTrigger aria-label="Page beside chat" className="guide-picker">
            <SelectValue />
          </SelectTrigger>
          <SelectContent collisionPadding={8} className="max-h-[min(24rem,var(--radix-select-content-available-height))]">
            {APP_VIEWS.map(id => (
              <SelectItem key={id} value={id}>
                {id === 'chat' ? (floating ? 'Return to chat' : 'Open beside chat') : JAIT_PAGES[id].title}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        {floating && <>
          <TooltipHint content="Return to chat">
            <Button type="button" variant="ghost" size="panel-icon" aria-label="Return to chat" onClick={() => onNavigate('chat')}>
              <ArrowLeft aria-hidden="true" />
            </Button>
          </TooltipHint>
          {!mini && <TooltipHint content={pinned ? 'Unpin chat' : 'Pin chat here'}>
            <Button type="button" variant="ghost" size="panel-icon" aria-pressed={pinned} aria-label={pinned ? 'Unpin' : 'Pin'} onClick={onPin}>
              <PinIcon aria-hidden="true" />
            </Button>
          </TooltipHint>}
          <TooltipHint content={mini ? 'Show chat' : 'Minimize chat'}>
            <Button type="button" variant="ghost" size="panel-icon" aria-label={mini ? 'Chat' : 'Hide'} onClick={onMinimize}>
              <SizeIcon aria-hidden="true" />
            </Button>
          </TooltipHint>
        </>}
        {paired && <Button type="button" variant={paused ? 'selected' : 'ghost'} size="panel" onClick={onPause}>
          {paused ? 'Resume' : 'Pause'}
        </Button>}
        <Button type="button" variant="outline" size="panel" onClick={onClose}>{paired ? 'Stop' : 'Close'}</Button>
      </div>
      <div className="guide-hint" role="status" aria-atomic="true">
        {hint && <><Crosshair aria-hidden="true" className="size-icon-sm shrink-0" />{hint}</>}
      </div>
    </div>
  )
}
