import { useEffect, useId, useRef, useState, type ReactNode } from 'react'
import { Check, ChevronsUpDown, Search } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { Switch } from '@/components/ui/switch'
import { cn } from '@/lib/utils'

export function MachineSwitch({ title, checked, onChange, children, disabled }: {
  title: string
  checked: boolean
  onChange: (checked: boolean) => void
  children?: ReactNode
  disabled?: boolean
}) {
  const hint = useId()
  return <label className="flex min-h-11 cursor-pointer items-center justify-between gap-3 text-sm">
    <span className="min-w-0">
      <span className="font-medium">{title}</span>
      {children && <span id={hint} className="mt-0.5 block text-xs text-muted-foreground">{children}</span>}
    </span>
    <Switch aria-label={title} aria-describedby={children ? hint : undefined} disabled={disabled}
      checked={checked} onCheckedChange={onChange} />
  </label>
}

export interface Choice {
  value: string
  label: string
  hint?: string
  disabled?: boolean
}

/** Lists can contain hundreds of owner projects, nodes or saved SSH accounts. */
export function MachineChoice({ label, options, value, onChange, placeholder, disabled }: {
  label: string
  options: Choice[]
  value: string
  onChange: (value: string) => void
  placeholder: string
  disabled?: boolean
}) {
  const [open, setOpen] = useState(false)
  const [query, setQuery] = useState('')
  const [index, setIndex] = useState(0)
  const list = useId()
  const input = useRef<HTMLInputElement>(null)
  const current = options.find(o => o.value === value)
  const results = options.filter(o => [o.label, o.hint].some(text => text?.toLowerCase().includes(query.trim().toLowerCase())))
  const active = Math.min(index, results.length - 1)
  const activeId = open && active >= 0 ? `${list}-${active}` : undefined
  useEffect(() => {
    if (activeId) document.getElementById(activeId)?.scrollIntoView({ block: 'nearest' })
  }, [activeId])
  function choose(option?: Choice) {
    if (!option || option.disabled) return
    onChange(option.value)
    setOpen(false)
  }
  return <div className="min-w-0 space-y-1">
    <div className="text-sm font-medium">{label}</div>
    <Popover open={open} onOpenChange={show => {
      setOpen(show)
      setQuery('')
      setIndex(Math.max(0, options.findIndex(item => item.value === value)))
    }}>
      <PopoverTrigger asChild>
        <Button type="button" aria-label={label} disabled={disabled || !options.length} variant="outline"
          className="w-full min-w-0 justify-between px-3 font-normal [@media(pointer:coarse)]:min-h-11">
          <span className="truncate">{current?.label || placeholder}</span><ChevronsUpDown aria-hidden="true" />
        </Button>
      </PopoverTrigger>
      <PopoverContent align="start" collisionPadding={8} aria-label={label}
        onOpenAutoFocus={e => { e.preventDefault(); input.current?.focus() }}
        className="z-[70] flex max-h-[min(22rem,var(--radix-popover-content-available-height))] w-[min(24rem,calc(100vw-2rem))] flex-col overflow-hidden p-0">
        <div className="flex items-center gap-1 border-b px-3">
          <Search className="size-icon-md text-muted-foreground" aria-hidden="true" />
          <Input ref={input} role="combobox" aria-label={`Find ${label.toLowerCase()}`} autoComplete="off"
            aria-expanded={open} aria-controls={list} aria-activedescendant={activeId} placeholder="Filter…"
            className="border-0 bg-transparent shadow-none focus-visible:ring-0" value={query}
            onChange={event => { setIndex(0); setQuery(event.target.value) }}
            onKeyDown={event => {
              if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
                event.preventDefault()
                setIndex(Math.max(0, Math.min(results.length - 1, active + (event.key === 'ArrowDown' ? 1 : -1))))
              } else if (event.key === 'Enter') {
                event.preventDefault()
                choose(results[active])
              }
            }} />
        </div>
        <div id={list} role="listbox" aria-label={label} className="min-h-0 overflow-y-auto p-1">
          {results.map((o, i) => <button type="button" tabIndex={-1} role="option" key={o.value} id={`${list}-${i}`}
            aria-selected={value === o.value} disabled={o.disabled} onClick={() => choose(o)} onMouseMove={() => setIndex(i)}
            className={cn('flex min-h-11 w-full items-center justify-between gap-3 rounded-md px-2 py-1.5 text-left text-sm disabled:text-muted-foreground',
              active === i && 'bg-accent text-accent-foreground')}>
            <span className="min-w-0 [overflow-wrap:anywhere]">{o.label}
              {o.hint && <span className="block text-xs text-muted-foreground">{o.hint}</span>}
            </span>
            {value === o.value && <Check className="size-icon-md shrink-0" aria-hidden="true" />}
          </button>)}
          {!results.length && <p className="p-3 text-sm text-muted-foreground">No matches found.</p>}
        </div>
      </PopoverContent>
    </Popover>
  </div>
}
