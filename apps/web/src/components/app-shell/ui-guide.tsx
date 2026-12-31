import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import { JAIT_PAGES } from '@jait/shared'
import { APP_VIEWS, type AppView } from '@/lib/app-view'
import { exposed, overlaps, useGuideMotion } from './guide-motion'
import { guideControls, guideLinkDestination, type GuideTarget } from './guide-targets'
import { GuideToolbar } from './guide-toolbar'
import { preferenceChange, type SettingsEvent } from './settings-follow'
import './ui-guide.css'

const approval = () => document.querySelector('[aria-label="Tool approval"], [data-testid="background-secret-prompt"], [data-testid="browser-handoff-prompt"]')
function protectedView() {
  // Mobile navigation keeps its closed drawer mounted and inert.
  return Boolean(approval()) || [...document.querySelectorAll<HTMLElement>('[aria-modal="true"], dialog[open], [role="dialog"][data-state="open"]')]
    .some(el => !el.closest('[inert], [hidden], [aria-hidden=true]') && el.getClientRects().length)
}

const narrow = () => matchMedia('(max-width: 640px)').matches
const interrupted = 'Guidance interrupted. Inspect before continuing.'

export function useUiGuide(session: string | null, refresh?: (signal: AbortSignal) => Promise<object | null>) {
  const [mode, setMode] = useState<'off' | 'manual' | 'paired'>('off')
  const [page, setPage] = useState<AppView>('chat')
  const [settingsTab, setSettingsTab] = useState<string>()
  const [paused, setPaused] = useState(false)
  const [left, setLeft] = useState(false)
  const [pinned, setPinned] = useState(false)
  const [mini, setMini] = useState(false)
  const pending = useRef<{ id: string; change: NonNullable<ReturnType<typeof preferenceChange>>; dismissed: boolean } | null>(null)
  const readback = useRef<AbortController | null>(null)
  const [spotlight, setSpotlight] = useState('')
  const [hint, setHint] = useState('')
  const panel = useRef<HTMLDivElement>(null)
  const surface = useRef<HTMLDivElement>(null)
  const socket = useRef<WebSocket | null>(null)
  const marked = useRef<GuideTarget | null>(null)
  const dirty = useRef(false)
  const revision = useRef(0)
  const { motion, transition, cancel } = useGuideMotion(panel)
  const active = mode !== 'off'
  const paired = mode === 'paired'
  const floating = active && page !== 'chat'
  const controls = () => guideControls(page === 'chat' ? panel.current : surface.current, page)

  function clear(message = '') {
    setSpotlight('')
    marked.current?.element.removeAttribute('data-pointed')
    marked.current = null
    setHint(message)
  }

  function interrupt() {
    revision.current++
    cancel()
    clear()
  }

  function dismissFollow() {
    if (pending.current) pending.current.dismissed = true
    setSpotlight('')
  }

  function pause() {
    dismissFollow()
    interrupt()
    if (paired) setPaused(true)
  }

  function edited() {
    dirty.current = true
    pause()
  }

  function reset() {
    dirty.current = false
    setMode('off')
    setPage('chat')
    setSettingsTab(undefined)
    setPaused(false)
    setPinned(false)
    setMini(false)
    setLeft(false)
  }

  function disconnect(force = false) {
    interrupt()
    const ws = socket.current
    socket.current = null
    ws?.close()
    if (!force && dirty.current) {
      // Ending remote control must not unmount an unfinished form.
      setMode('manual')
      setPaused(false)
      setMini(false)
      setHint('Guidance stopped. Finish your edits here.')
    } else reset()
  }

  function canLeave() {
    return !dirty.current || window.confirm('Leave this page? Unsaved edits may be lost.')
  }

  function close() {
    dismissFollow()
    if (paired || socket.current) return disconnect()
    if (!canLeave()) return
    interrupt()
    if (floating) void transition(() => open('chat')).then(reset).catch(() => {})
    else reset()
  }

  function open(view: AppView, tab?: string) {
    clear()
    if (view === page && !tab) return
    setSettingsTab(tab)
    if (page === 'chat' || view === 'chat') setMini(view !== 'chat' && narrow())
    dirty.current = false
    setPage(view)
  }

  function switchPage(view: AppView, version?: number, tab?: string) {
    return transition(() => {
      if (version !== undefined) latest.current.verify(version)
      open(view, tab)
    }, floating && view !== 'chat' ? 'page' : 'move')
  }

  function navigate(view: AppView, tab?: string) {
    if ((view === page && !tab) || !canLeave()) return
    pause()
    void switchPage(view, undefined, tab).catch(() => {})
  }

  function adjust(change: () => void) {
    revision.current++
    void transition(change, 'panel').then(() => latest.current.check()).catch(() => {})
  }

  const followSettings: SettingsEvent = (source, event) => {
    if (!session || source !== session || !refresh) return
    if (event.type === 'tool_start') {
      const change = preferenceChange(event.args)
      if (!change || typeof event.call_id !== 'string' || pending.current?.id === event.call_id) return
      pending.current = { id: event.call_id, change, dismissed: false }
    }
    const request = pending.current
    if (!request) return
    if (event.type === 'done' || event.type === 'error') {
      pending.current = null
      if (!request.dismissed && spotlight) setHint('Could not confirm the change')
      return
    }
    if (request.id !== event.call_id) return
    const { change } = request
    const blocked = paired || socket.current || dirty.current || pinned || document.hidden
      || (floating && !spotlight) || (protectedView() && !approval())
    if (blocked) request.dismissed = true
    const show = !request.dismissed && !approval()
    const result = event.type === 'tool_result'
    if (show && (!result || event.ok === true || spotlight)) {
      if (!spotlight || settingsTab !== change.tab) {
        interrupt()
        void transition(() => {
          setMode('manual')
          open('settings', change.tab)
          setMini(true)
          setSpotlight(change.id)
        }).catch(() => {})
      }
      setHint(!result ? 'Updating ' + change.label : event.ok === true
        ? 'Checking ' + change.label : change.label + ' was not updated')
    }
    if (!result) return
    pending.current = null
    if (event.ok !== true) return
    readback.current?.abort()
    const controller = new AbortController()
    readback.current = controller
    const version = revision.current
    void refresh(controller.signal).then(saved => {
      if (!show || controller.signal.aborted || revision.current !== version) return
      setHint(change.matches(saved) ? 'Saved · ' + change.label : 'Could not verify ' + change.label)
    })
  }

  useLayoutEffect(() => {
    const root = surface.current
    if (!root || !spotlight) return
    let target: HTMLElement | null = null
    const reveal = () => {
      const next = root.querySelector<HTMLElement>('#' + spotlight)
      if (!next || next === target) return
      target?.removeAttribute('data-pointed')
      target = next
      target.dataset.pointed = ''
      target.scrollIntoView({ block: 'center', inline: 'nearest', behavior: 'instant' })
    }
    const observer = new MutationObserver(reveal)
    observer.observe(root, { subtree: true, childList: true })
    reveal()
    return () => {
      observer.disconnect()
      target?.removeAttribute('data-pointed')
    }
  }, [spotlight])

  function snapshot() {
    const blocked = protectedView() || document.hidden
    const entries = blocked ? [] : controls()
    const target = marked.current
    return {
      pages: APP_VIEWS, page, paused: paused || blocked, side: left ? 'left' : 'right', pinned, minimized: mini,
      ready: entries.length > 0, edited: dirty.current,
      targets: entries.map(item => item.id),
      labels: Object.fromEntries(entries.map(item => [item.id, item.label])),
      actions: paused || dirty.current ? [] : entries.filter(item => item.activate).map(item => item.id),
      highlighted: entries.find(item => item.element === target?.element)?.id,
      selected: entries.find(item => item.element.matches('[aria-selected=true],[aria-pressed=true]'))?.id,
      month: page === 'calendar' ? surface.current?.querySelector<HTMLElement>('[data-guide-month]')?.dataset.guideMonth : undefined,
    }
  }

  function verify(version: number) {
    if (revision.current !== version || !paired || paused || protectedView() || document.hidden) throw new Error(interrupted)
  }

  // Move only if the page target would be covered. A pin is a hard constraint.
  async function fit(element: HTMLElement) {
    if (!floating || !panel.current) return
    const box = element.getBoundingClientRect()
    const chat = panel.current.getBoundingClientRect()
    if (!overlaps(box, chat)) return
    if (pinned) throw new Error('Unpin or minimize chat to reveal this control.')
    const opposite = { top: chat.top, bottom: chat.bottom, left: innerWidth - chat.right, right: innerWidth - chat.left }
    if (!narrow() && !overlaps(box, opposite)) await transition(() => setLeft(!left), 'panel')
    else if (!mini) await transition(() => setMini(true), 'panel')
  }

  // Native Tab navigation may focus a control underneath the floating chat.
  // Leave the user's focus in place and move the panel, just as for a reveal.
  function focusPage(event: React.FocusEvent<HTMLDivElement>) {
    const element = event.target
    if (!element.matches(':focus-visible') || protectedView()) return
    pause()
    if (exposed(element)) return
    void fit(element).catch(() => {
      if (document.activeElement === element) setHint('Move or minimize chat to see the focused control.')
    })
  }

  function find(id: string) {
    const entry = controls().find(item => item.id === id)
    if (!entry) throw new Error('Control unavailable or ambiguous. Inspect the current page.')
    return entry
  }

  async function point(id: string, activate: boolean, version: number) {
    flushSync(() => clear())
    const entry = find(id)
    if (activate && !entry.activate) throw new Error('This control is for showing only.')
    const { element } = entry
    const reveal = () => element.scrollIntoView({ block: 'center', inline: 'nearest', behavior: 'instant' })
    reveal()
    await fit(element)
    latest.current.verify(version)
    const current = latest.current.find(id)
    if (element !== current.element) throw new Error('The control changed. Inspect the page again.')
    if (!exposed(element)) reveal()
    if (!exposed(element)) throw new Error('Control obscured. Move chat or take over this step.')
    if (activate) {
      const run = current.activate
      if (!run) throw new Error('This control is for showing only.')
      flushSync(run)
      return
    }
    element.dataset.pointed = ''
    marked.current = current
    flushSync(() => setHint(current.label))
    if (!exposed(element)) {
      clear()
      throw new Error('The target is covered. Move chat or take over this step.')
    }
  }

  async function step(action: string, target: string) {
    if (action === 'inspect') return
    const version = revision.current
    verify(version)
    if (dirty.current && (action === 'navigate' || action === 'activate')) {
      throw new Error('The user edited this page. Ask them to finish and leave it.')
    }
    if (action === 'navigate') {
      const view = APP_VIEWS.find(id => id === target)
      if (!view) throw new Error('Unknown page.')
      await switchPage(view, version)
    } else if (action === 'move') {
      if (!floating || pinned) throw new Error('Open a page first or ask the user to unpin chat.')
      if (!['minimize', 'restore', 'left', 'right'].includes(target)) throw new Error('Unknown panel position.')
      await transition(() => {
        latest.current.verify(version)
        if (target === 'minimize' || target === 'restore') setMini(target === 'minimize')
        else setLeft(target === 'left')
      }, 'panel')
      if (marked.current) await latest.current.fit(marked.current.element)
    } else if (action === 'show' || action === 'activate') {
      await point(target, action === 'activate', version)
    } else throw new Error('Unsupported operation.')
    latest.current.verify(version)
  }

  function check() {
    if (!active) return
    if (approval()) {
      if (paired || !dirty.current) disconnect()
      else if (mini) setMini(false)
      return
    }
    if (protectedView() || document.hidden) {
      if (paired && !paused) pause()
      return
    }
    const target = marked.current
    if (motion.current || !target) return
    const { id, element } = target
    if (!controls().some(item => item.id === id && item.element === element)) {
      pause()
      setHint('This control is no longer available.')
      return
    }
    if (exposed(element)) return
    void fit(element).then(() => {
      if (marked.current === target && !exposed(element)) throw new Error('Control obscured')
    }).catch(() => {
      if (marked.current !== target) return
      pause()
      setHint('Move chat to see this control.')
    })
  }

  const latest = useRef({ snapshot, verify, step, fit, find, check, close, disconnect, active, navigate, canLeave })
  latest.current = { snapshot, verify, step, fit, find, check, close, disconnect, active, navigate, canLeave }

  // Keep the link context stable when the chat transcript streams.
  const links = useMemo(() => active ? {
    settingsTab,
    open(href: string) {
      const destination = guideLinkDestination(href)
      if (!destination) return !latest.current.canLeave()
      latest.current.navigate(destination.page, destination.tab)
      return true
    },
  } : null, [active, settingsTab])

  useEffect(() => {
    if (!session) return
    function keyboard(event: KeyboardEvent) {
      if (!event.isTrusted || event.defaultPrevented || event.repeat) return
      if (event.key === 'Escape' && !event.shiftKey && !event.altKey && !event.ctrlKey && !event.metaKey
          && !event.isComposing && (latest.current.active || socket.current) && !protectedView() && !document.querySelector('[role=listbox][data-state=open]')) {
        event.preventDefault()
        // The same Escape must not also clear a search or dismiss an unfinished editor.
        event.stopPropagation()
        latest.current.close()
        return
      }
      if (!import.meta.env.DEV || !['localhost', '127.0.0.1'].includes(location.hostname)) return
      if (!event.altKey || !event.shiftKey || event.code !== 'KeyG' || latest.current.active || socket.current || protectedView()) return
      event.preventDefault()
      const key = prompt('Allow local MCP guidance in this chat? Enter the 64-character guide key. Esc stops guidance.')
      if (!key || !/^[a-f0-9]{64}$/.test(key)) return
      const ws = new WebSocket('ws://127.0.0.1:17846/web')
      socket.current = ws
      ws.onopen = () => { if (socket.current === ws) ws.send(key) }
      ws.onclose = () => { if (socket.current === ws) latest.current.disconnect() }
      ws.onmessage = async ({ data }) => {
        if (socket.current !== ws) return
        if (data === 'ready') {
          if (protectedView()) return latest.current.disconnect()
          flushSync(() => setMode('paired'))
          return
        }
        let id: string | undefined
        try {
          const message = JSON.parse(data)
          id = message.id
          await latest.current.step(message.action, message.target)
          if (socket.current === ws && ws.readyState === WebSocket.OPEN) {
            ws.send(JSON.stringify({ id, state: latest.current.snapshot() }))
          }
        } catch (error) {
          if (socket.current === ws && ws.readyState === WebSocket.OPEN) {
            ws.send(JSON.stringify({ id, error: error instanceof Error ? error.message : 'Step failed.' }))
          }
        }
      }
    }
    window.addEventListener('keydown', keyboard, true)
    return () => {
      pending.current = null
      readback.current?.abort()
      window.removeEventListener('keydown', keyboard, true)
      latest.current.disconnect(true)
    }
  }, [session])

  useLayoutEffect(() => {
    const chat = panel.current
    const view = surface.current
    if (!floating || !chat || !view) return
    // Keep the original workspace mounted but out of the tab order behind the page.
    const background = Array.from(chat.parentElement?.children ?? [])
      .filter((child): child is HTMLElement => child instanceof HTMLElement && child !== chat && child !== view && !child.inert)
    background.forEach(child => { child.inert = true })
    // Only the mobile surface reserves space for the panel. Updating an
    // inherited property on desktop invalidates the page on every frame.
    const measure = () => {
      if (narrow()) view.style.setProperty('--guide-height', chat.offsetHeight + 'px')
    }
    measure()
    const size = new ResizeObserver(measure)
    size.observe(chat)
    return () => {
      size.disconnect()
      background.forEach(child => { child.inert = false })
    }
  }, [floating])

  useEffect(() => {
    if (!active) return
    let frame = 0
    const schedule = () => {
      if (!frame) frame = requestAnimationFrame(() => { frame = 0; latest.current.check() })
    }
    const visibility = () => latest.current.check()
    const observer = new MutationObserver(schedule)
    observer.observe(document.body, {
      childList: true, subtree: true, attributes: true,
      attributeFilter: ['hidden', 'inert', 'disabled', 'aria-hidden', 'aria-disabled', 'aria-modal', 'data-state', 'class', 'style'],
    })
    window.addEventListener('resize', schedule)
    window.addEventListener('scroll', schedule, true)
    document.addEventListener('visibilitychange', visibility)
    return () => {
      cancelAnimationFrame(frame)
      observer.disconnect()
      window.removeEventListener('resize', schedule)
      window.removeEventListener('scroll', schedule, true)
      document.removeEventListener('visibilitychange', visibility)
    }
  }, [active])

  const toolbar = active && <GuideToolbar
    page={page} paired={paired} paused={paused} pinned={pinned} mini={mini} hint={hint}
    onNavigate={navigate}
    onDragStart={pause}
    onPin={() => { revision.current++; cancel(); setPinned(!pinned) }}
    onMinimize={() => adjust(() => setMini(value => !value))}
    onPause={() => { if (paused) { clear(); setPaused(false) } else pause() }}
    onClose={close}
  />
  return {
    active, page, floating, toolbar, navigate, canLeave, links, followSettings,
    focusChat: (focus: () => void) => {
      if (floating && mini) void transition(() => setMini(false), 'panel').then(focus).catch(() => {})
      else focus()
    },
    start: () => { if (session && !socket.current && !approval()) setMode('manual') },
    panelProps: floating ? {
      ref: panel, className: 'guide-panel bg-background text-foreground',
      'data-side': left ? 'left' : 'right', 'data-mini': mini,
    } : { ref: panel, 'data-guide-home': active || undefined },
    surfaceProps: {
      ref: surface, className: 'guide-surface bg-background text-foreground',
      'data-guide-page': page, 'aria-label': JAIT_PAGES[page].title, role: 'region',
      onPointerDownCapture: pause, onKeyDownCapture: pause, onWheelCapture: pause, onFocusCapture: focusPage,
      // Let the control consume its first keystroke before a pause re-renders the shell.
      onInput: edited, onChange: edited, onDrop: edited,
    },
  }
}
