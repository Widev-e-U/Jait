import { useId, useState } from 'react'
import { ChevronDown, ChevronRight } from 'lucide-react'

export function useSidebarSection(searching: boolean) {
  const id = useId()
  const [expanded, setExpanded] = useState(true)
  const [searchExpanded, setSearchExpanded] = useState(true)
  const open = searching ? searchExpanded : expanded
  const setOpen = searching ? setSearchExpanded : setExpanded

  return {
    toggleProps: { expanded: open, controls: id, onClick: () => setOpen(current => !current) },
    contentProps: { id, hidden: !open },
  }
}

interface SidebarSectionToggleProps {
  children: string
  expanded: boolean
  controls: string
  onClick: () => void
}

export function SidebarSectionToggle({ children, expanded, controls, onClick }: SidebarSectionToggleProps) {
  const Chevron = expanded ? ChevronDown : ChevronRight
  return (
    <button
      type="button"
      aria-expanded={expanded}
      aria-controls={controls}
      onClick={onClick}
      className="group/section-toggle flex min-h-8 min-w-0 flex-1 items-center gap-1.5 rounded px-2 text-left text-compact-label font-medium text-muted-foreground hover:text-foreground focus-visible:outline focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring [@media(pointer:coarse)]:min-h-11"
    >
      <span className="truncate">{children}</span>
      <Chevron aria-hidden="true" className="size-3 shrink-0 -translate-y-px opacity-0 [@media(hover:hover)]:group-hover/section-toggle:opacity-100" />
    </button>
  )
}
