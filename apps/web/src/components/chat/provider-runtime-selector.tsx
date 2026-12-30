import { useMemo } from 'react'
import { Check, ChevronDown, Eye, Shield } from 'lucide-react'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { cn } from '@/lib/utils'
import { type ProviderId, type RuntimeMode } from '@/lib/agents-api'
import { useProviders } from '@/hooks/useProviders'
import { TooltipHint } from '@/components/ui/tooltip'

interface ProviderRuntimeSelectorProps {
  provider: ProviderId
  value: RuntimeMode
  onChange: (mode: RuntimeMode) => void
  disabled?: boolean
  terminalChat?: boolean
  className?: string
  compact?: boolean
}

const MODE_LABELS: Record<RuntimeMode, { label: string; description: string; icon: typeof Shield }> = {
  'full-access': {
    label: 'Full access',
    description: 'Provider runs without approval prompts when supported.',
    icon: Shield,
  },
  supervised: {
    label: 'Supervised',
    description: 'Provider asks for approvals when it supports them.',
    icon: Eye,
  },
}

export function ProviderRuntimeSelector({ provider, value, onChange, disabled, terminalChat, className, compact = false }: ProviderRuntimeSelectorProps) {
  const { providers } = useProviders()

  const supportedModes = useMemo<RuntimeMode[]>(() => {
    const modes = providers.find((entry) => entry.id === provider)?.modes
    if (!modes || modes.length === 0) return ['supervised', 'full-access']
    return modes as RuntimeMode[]
  }, [provider, providers])

  if (terminalChat) {
    return (
      <TooltipHint side="bottom" content="Paired terminal chats require Supervised access">
        <span className={cn('flex h-8 items-center gap-1 px-1.5 text-xs font-medium text-muted-foreground', className)}
          role="img" aria-label="Supervised access required for this paired terminal">
          <Eye className="size-icon-md" aria-hidden />
          {!compact && <span>Supervised</span>}
        </span>
      </TooltipHint>
    )
  }
  if (supportedModes.length <= 1) return null

  const activeMode = supportedModes.includes(value) ? value : supportedModes[0]
  const activeDef = MODE_LABELS[activeMode]
  const ActiveIcon = activeDef.icon

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild disabled={disabled}>
        <TooltipHint side="bottom" content={`Runtime: ${activeDef.label}`}>
        <button
          type="button"
          className={cn(
            'flex h-8 items-center gap-1 rounded-md border border-transparent px-1.5 py-1 text-xs font-medium text-muted-foreground',
            'hover:text-foreground hover:bg-muted/60 transition-colors',
            'focus-visible:outline-none focus-visible:border-ring/60 focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-ring/50',
            'disabled:pointer-events-none disabled:opacity-50',
            className,
          )}
          aria-label={`Runtime: ${activeDef.label}`}
        >
          <ActiveIcon className="h-4 w-4" />
          {!compact && <span>{activeDef.label}</span>}
          <ChevronDown className="h-3 w-3 opacity-60" />
        </button>
        </TooltipHint>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" side="top" className="w-64">
        {supportedModes.map((mode) => {
          const def = MODE_LABELS[mode]
          const Icon = def.icon
          const active = activeMode === mode
          return (
            <DropdownMenuItem key={mode} onClick={() => onChange(mode)} className="flex items-start justify-between gap-3">
              <div className="flex min-w-0 items-start gap-2">
                <Icon className="mt-0.5 h-4 w-4 shrink-0" />
                <div className="min-w-0">
                  <div className="truncate text-sm font-medium">{def.label}</div>
                  <div className="text-xs text-muted-foreground">{def.description}</div>
                </div>
              </div>
              {active && <Check className="mt-0.5 h-4 w-4 shrink-0" />}
            </DropdownMenuItem>
          )
        })}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
