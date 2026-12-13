import { Children } from 'react'
import { describe, expect, it } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'

import {
  Conversation,
  groupTerminalReceipts,
  TerminalReceiptGroup,
  computeNewTurnTailPadding,
  findConversationItemIndex,
  getConversationItemZIndex,
  findPreviousMessageIndex,
  getPreviousMessagePreview,
  INITIAL_CONVERSATION_SCROLL_OFFSET,
  isInitialTranscriptFill,
  LOAD_MORE_SCROLL_THRESHOLD_PX,
  pickScrollAnchor,
  positionConversationAtBottom,
  resolvePendingEditJumpIndex,
  resolvePrependScrollAdjustment,
  scrollAnchorDelta,
  shouldLoadOlderMessages,
  shouldShowPreviousMessagePreview,
  shouldSuppressVirtualScrollAdjustment,
  unwrapConversationChildKey,
} from './conversation'

describe('Conversation', () => {
  it('groups consecutive terminal receipts while preserving failures and other notices', () => {
    const receipt = (content: string) => ({ role: 'user' as const, kind: 'system-notice' as const, content })
    const messages = [receipt('Background terminal result · finished (exit 0)'), receipt('Background terminal result · failed (exit 1)'), receipt('Other notice'), receipt('Background terminal result · finished (exit 0)')]
    const groups = groupTerminalReceipts(messages)
    expect([...groups.keys()]).toEqual([0])
    const markup = renderToStaticMarkup(<TerminalReceiptGroup receipts={groups.get(0)!} />)
    expect(markup).toContain('2 terminal command results')
    expect(markup).toContain('1 failed or cancelled')
    expect(markup).toContain('Terminal command failed (exit 1)')
    expect(markup).toContain('<details')
  })

  it('elevates the entire edited virtual row above neighboring tool rows', () => {
    expect(getConversationItemZIndex('.0:$message-2', 'message-2')).toBe(30)
    expect(getConversationItemZIndex('.0:$message-1', 'message-2')).toBeUndefined()
  })

  it('starts at the lowest available scroll position before the chat paints', () => {
    expect(INITIAL_CONVERSATION_SCROLL_OFFSET).toBe(Number.MAX_SAFE_INTEGER)
  })

  describe('findPreviousMessageIndex', () => {
    const promptIndices = [3, 4, 5]
    const getStart = (index: number) => [0, 400, 900][index - 3]!

    it('targets the top of the message the viewport is reading', () => {
      // Scrolled 50px into message 5 — jumping up reveals that message's start.
      expect(findPreviousMessageIndex(promptIndices, 950, getStart)).toBe(5)
      expect(findPreviousMessageIndex(promptIndices, 450, getStart)).toBe(4)
    })

    it('walks upward instead of re-targeting the message already at the top', () => {
      // Parked exactly on message 4 — jumping again must reach 3, not 4.
      expect(findPreviousMessageIndex(promptIndices, 400, getStart)).toBe(3)
    })

    it('falls back to the first prompt while inside the leading padding', () => {
      expect(findPreviousMessageIndex(promptIndices, 4, getStart)).toBe(3)
    })

    it('has nothing to jump to at the very top', () => {
      expect(findPreviousMessageIndex(promptIndices, 0, getStart)).toBeNull()
      expect(findPreviousMessageIndex([], 500, getStart)).toBeNull()
    })

    it('skips assistant replies and lands on the prompt that started the turn', () => {
      const starts = [0, 200, 900, 1000]
      const getTurnStart = (index: number) => starts[index]!
      expect(findPreviousMessageIndex([0, 2], 1200, getTurnStart)).toBe(2)
      expect(findPreviousMessageIndex([0, 2], 900, getTurnStart)).toBe(0)
      expect(findPreviousMessageIndex([0, 2], 0, getTurnStart)).toBeNull()
    })

    it('never jumps down to a prompt that is still below the fold', () => {
      expect(findPreviousMessageIndex([3], 500, () => 1000)).toBeNull()
    })

    it('reads only a small fraction of the measurements in a long chat', () => {
      const indices = Array.from({ length: 1024 }, (_, index) => index * 2)
      let reads = 0
      const getRowStart = (index: number) => {
        reads += 1
        return index * 100
      }
      expect(findPreviousMessageIndex(indices, 150_010, getRowStart)).toBe(1500)
      expect(reads).toBeLessThanOrEqual(11)
    })
  })

  describe('previous message preview visibility', () => {
    it('stays hidden while the chat is at the bottom and auto-following', () => {
      expect(shouldShowPreviousMessagePreview({
        scrollTop: 4_000,
        isAtBottom: true,
        stickToBottom: true,
      })).toBe(false)
    })

    it('appears after the user scrolls upward away from auto-follow', () => {
      expect(shouldShowPreviousMessagePreview({
        scrollTop: 2_000,
        isAtBottom: false,
        stickToBottom: false,
      })).toBe(true)
    })
  })

  describe('getPreviousMessagePreview', () => {
    it('flattens multiline prompts into a single preview row', () => {
      expect(getPreviousMessagePreview(['First line\n\nSecond line'], 0)).toBe('First line Second line')
    })

    it('uses a readable fallback for text-less turns', () => {
      expect(getPreviousMessagePreview([''], 0)).toBe('Previous message')
      expect(getPreviousMessagePreview(undefined, null)).toBe('Previous message')
    })
  })

  describe('isInitialTranscriptFill', () => {
    it('treats the first batch of loaded history as an opening, not a new turn', () => {
      // Mounted empty while history loaded, then filled — opening the chat must
      // land at the bottom rather than smooth-scrolling the whole transcript.
      expect(isInitialTranscriptFill(true, 12)).toBe(true)
    })

    it('still top-aligns the prompt that starts a brand-new chat', () => {
      expect(isInitialTranscriptFill(true, 1)).toBe(false)
    })

    it('top-aligns every turn sent after the transcript is on screen', () => {
      expect(isInitialTranscriptFill(false, 12)).toBe(false)
      expect(isInitialTranscriptFill(false, 1)).toBe(false)
    })

    it('has nothing to skip for an empty transcript', () => {
      expect(isInitialTranscriptFill(true, 0)).toBe(false)
    })
  })

  it('positions the scroll element at the bottom synchronously', () => {
    const scrollElement = { scrollHeight: 640, scrollTop: 0 }

    positionConversationAtBottom(scrollElement)

    expect(scrollElement.scrollTop).toBe(640)
  })

  it('covers the transcript while its initial scroll position is set', () => {
    const markup = renderToStaticMarkup(
      <Conversation messageContents={['Latest message']}>
        <div>Latest message</div>
      </Conversation>,
    )

    expect(markup).toContain('role="status" aria-label="Loading conversation" data-testid="conversation-positioning-skeleton"')
    expect(markup).toContain('visibility:hidden')
    expect(markup).toContain('motion-safe:animate-pulse')
  })

  it('shows the same skeleton while waiting for history', () => {
    const markup = renderToStaticMarkup(<Conversation loading loadingLabel="Loading chat" />)

    expect(markup).toContain('role="status" aria-label="Loading chat" data-testid="conversation-positioning-skeleton"')
    expect(markup).not.toContain('data-conversation-scroll')
    expect(markup).toContain('motion-safe:animate-pulse')
  })
})

describe('shouldLoadOlderMessages', () => {
  it('requests earlier messages when the loaded window cannot scroll at all', () => {
    // The regression: a chat opens on a tiny message window that often does not
    // overflow the viewport. With no overflow the container emits no scroll
    // events, so a scroll-only trigger never fires and scrolling up produces
    // nothing — no matter how much history the session actually has.
    expect(shouldLoadOlderMessages({ scrollTop: 0, scrollHeight: 400, clientHeight: 900 })).toBe(true)
  })

  it('treats an exactly-fitting window as unscrollable', () => {
    expect(shouldLoadOlderMessages({ scrollTop: 0, scrollHeight: 900, clientHeight: 900 })).toBe(true)
  })

  it('requests earlier messages near the top of a scrollable list', () => {
    expect(shouldLoadOlderMessages({
      scrollTop: LOAD_MORE_SCROLL_THRESHOLD_PX - 1,
      scrollHeight: 5000,
      clientHeight: 900,
    })).toBe(true)
  })

  it('stays quiet while the user is reading below the threshold', () => {
    expect(shouldLoadOlderMessages({
      scrollTop: LOAD_MORE_SCROLL_THRESHOLD_PX,
      scrollHeight: 5000,
      clientHeight: 900,
    })).toBe(false)
    expect(shouldLoadOlderMessages({ scrollTop: 4100, scrollHeight: 5000, clientHeight: 900 })).toBe(false)
  })

  it('ignores sub-pixel overflow that cannot actually be scrolled', () => {
    expect(shouldLoadOlderMessages({ scrollTop: 0, scrollHeight: 900.4, clientHeight: 900 })).toBe(true)
  })
})

describe('conversation scroll container', () => {
  it('renders a scroll container that keeps mobile pull-to-refresh out of the chat surface', () => {
    const markup = renderToStaticMarkup(
      <Conversation messageContents={['hello']}>
        <div>hello</div>
      </Conversation>,
    )

    // Scroll container uses the overflow-y-auto utility class...
    expect(markup).toContain('overflow-y-auto')
    // Suppress both scroll chaining and native boundary bounce.
    expect(markup).toContain('-webkit-overflow-scrolling:touch')
    expect(markup).toContain('overscroll-behavior-y:none')
    expect(markup).toContain('touch-action:pan-y')
  })

  it('keeps the chat surface mounted while the initial history is still loading', () => {
    const markup = renderToStaticMarkup(
      <Conversation loading loadingLabel="Loading chat" messageContents={['hello']}>
        <div>hello</div>
      </Conversation>,
    )

    // The scroll container stays mounted (existing messages remain in the DOM tree)...
    expect(markup).toContain('overflow-y-auto')
    // ...a reserved sizer slot for the message is rendered...
    expect(markup).toContain('height:120px')
    expect(markup).toContain('role="status" aria-label="Loading chat" data-testid="conversation-positioning-skeleton"')
    expect(markup).not.toContain('sticky top-3')
  })

})

describe('scroll anchoring', () => {
  it('anchors to the first item still on screen, keeping its partial offset', () => {
    // User is partway through the second message: the first is fully scrolled
    // past, the second straddles the top edge.
    expect(pickScrollAnchor([
      { key: 'm1', top: -420, height: 300 },
      { key: 'm2', top: -120, height: 260 },
      { key: 'm3', top: 140, height: 200 },
    ])).toEqual({ key: 'm2', offset: -120 })
  })

  it('anchors to the top item when the list starts below the fold', () => {
    expect(pickScrollAnchor([
      { key: 'm1', top: 0, height: 100 },
      { key: 'm2', top: 100, height: 100 },
    ])).toEqual({ key: 'm1', offset: 0 })
  })

  it('ignores items with no key and returns null when nothing is on screen', () => {
    expect(pickScrollAnchor([{ key: '', top: 10, height: 50 }])).toBeNull()
    expect(pickScrollAnchor([{ key: 'm1', top: -300, height: 100 }])).toBeNull()
    expect(pickScrollAnchor([{ key: 'm1', top: 850, height: 100 }], 800)).toBeNull()
    expect(pickScrollAnchor([])).toBeNull()
  })

  it('corrects by exactly the amount the anchored item moved', () => {
    // 900px of older messages prepended above the anchor: it now sits 900px
    // lower, so scrollTop must advance by 900 to leave the view unchanged.
    expect(scrollAnchorDelta(780, -120)).toBe(900)
    // A streaming card above the viewport grew by 40px.
    expect(scrollAnchorDelta(-80, -120)).toBe(40)
  })

  it('does not write scrollTop for sub-pixel drift', () => {
    // Rounding jitter every animation frame would itself read as flicker.
    expect(scrollAnchorDelta(-120.2, -120)).toBe(0)
    expect(scrollAnchorDelta(-120, -120)).toBe(0)
  })

  describe('history prepend compensation', () => {
    const baseline = {
      firstKey: 'm1',
      firstStart: 0,
    }

    it('ignores a live item appended while the history request is pending', () => {
      expect(resolvePrependScrollAdjustment({
        baseline,
        nextItems: [
          { key: 'm1', start: 0 },
          { key: 'm2', start: 200 },
          { key: 'm3', start: 400 },
          { key: 'live', start: 600 },
        ],
      })).toBeNull()
    })

    it('compensates only items prepended above when a live append lands too', () => {
      expect(resolvePrependScrollAdjustment({
        baseline,
        nextItems: [
          { key: 'old-1', start: 0 },
          { key: 'old-2', start: 100 },
          { key: 'm1', start: 250 },
          { key: 'm2', start: 450 },
          { key: 'm3', start: 650 },
          { key: 'live', start: 850 },
        ],
      })).toBe(250)
    })

    it('detects a prepend even when another item disappears in the same commit', () => {
      expect(resolvePrependScrollAdjustment({
        baseline,
        nextItems: [
          { key: 'old-1', start: 0 },
          { key: 'm1', start: 140 },
          { key: 'm2', start: 340 },
        ],
      })).toBe(140)
    })
  })
})

describe('locating the message to anchor at the top', () => {
  // Mirrors the real call shape: the transcript is passed as a nested array of
  // keyed messages, followed by the conditionally-rendered queue.
  const conversationChildren = (ids: string[], queue = false) =>
    Children.toArray([ids.map((id) => <div key={id} />), queue ? <div key="queue" /> : false])

  it('finds a message whose key React rewrote when flattening the children', () => {
    // The regression: `Children.toArray` turns key `m-2` into `.0:$m-2`, so
    // comparing the raw message id against the rendered key never matched and
    // the whole new-turn top anchoring silently did nothing.
    const items = conversationChildren(['m-1', 'm-2', 'm-3'])

    expect(String((items[1] as { key: string }).key)).not.toBe('m-2')
    expect(findConversationItemIndex(items, 'm-2')).toBe(1)
    expect(findConversationItemIndex(items, 'm-3')).toBe(2)
  })

  it('waits for the clicked row to enter edit mode before aligning it', () => {
    const items = conversationChildren(['m-1', 'm-2', 'm-3'])

    expect(resolvePendingEditJumpIndex(items, 1, null)).toBeNull()
    expect(resolvePendingEditJumpIndex(items, 1, 'm-3')).toBeNull()
    expect(resolvePendingEditJumpIndex(items, 1, 'm-2')).toBe(1)
  })

  it('still finds the newest message when the queue renders below it', () => {
    expect(findConversationItemIndex(conversationChildren(['m-1', 'm-2'], true), 'm-2')).toBe(1)
  })

  it('reports -1 for an unknown or absent target', () => {
    expect(findConversationItemIndex(conversationChildren(['m-1']), 'm-9')).toBe(-1)
    expect(findConversationItemIndex(conversationChildren(['m-1']), null)).toBe(-1)
    expect(findConversationItemIndex([], 'm-1')).toBe(-1)
  })

  it('restores keys that React escaped', () => {
    // `:` and `=` are the two characters toArray escapes on the way in, so a
    // round trip through React is the only honest check here.
    const weird = '019f:99=80'
    const [child] = conversationChildren([weird])
    expect(unwrapConversationChildKey(String((child as { key: string }).key))).toBe(weird)

    expect(unwrapConversationChildKey('.$m-1')).toBe('m-1')
    // Positional keys (an unkeyed child) have no original key to recover.
    expect(unwrapConversationChildKey('.0:1')).toBe('.0:1')
    expect(unwrapConversationChildKey('m-1')).toBe('m-1')
  })
})

describe('computeNewTurnTailPadding', () => {
  it('keeps a newly sent mobile message below the floating controls', () => {
    expect(computeNewTurnTailPadding({
      viewportHeight: 800,
      messageStart: 4_000,
      totalSize: 4_120,
      topInset: 64,
    })).toBe(616)
  })

  it('reserves the rest of the viewport below a newly sent user message', () => {
    expect(computeNewTurnTailPadding({
      viewportHeight: 800,
      messageStart: 4_000,
      totalSize: 4_120,
    })).toBe(680)
  })

  it('shrinks to zero once real reply content reaches the viewport bottom', () => {
    expect(computeNewTurnTailPadding({
      viewportHeight: 800,
      messageStart: 4_000,
      totalSize: 4_800,
    })).toBe(0)
    expect(computeNewTurnTailPadding({
      viewportHeight: 800,
      messageStart: 4_000,
      totalSize: 5_200,
    })).toBe(0)
  })
})

describe('shouldSuppressVirtualScrollAdjustment', () => {
  it('suppresses per-row scroll adjustments while pinned to the bottom', () => {
    expect(shouldSuppressVirtualScrollAdjustment({
      stickToBottom: true,
      detached: false,
      suppressAutoScroll: false,
      hasTopAnchor: false,
      toolCardAnchoring: false,
    })).toBe(true)
  })

  it('keeps native scroll adjustments when detached, top-anchored, click-suppressed, or tool-card anchoring', () => {
    expect(shouldSuppressVirtualScrollAdjustment({
      stickToBottom: false,
      detached: true,
      suppressAutoScroll: false,
      hasTopAnchor: false,
      toolCardAnchoring: false,
    })).toBe(false)
    expect(shouldSuppressVirtualScrollAdjustment({
      stickToBottom: true,
      detached: false,
      suppressAutoScroll: true,
      hasTopAnchor: false,
      toolCardAnchoring: false,
    })).toBe(false)
    expect(shouldSuppressVirtualScrollAdjustment({
      stickToBottom: true,
      detached: false,
      suppressAutoScroll: false,
      hasTopAnchor: true,
      toolCardAnchoring: false,
    })).toBe(false)
    expect(shouldSuppressVirtualScrollAdjustment({
      stickToBottom: true,
      detached: false,
      suppressAutoScroll: false,
      hasTopAnchor: false,
      toolCardAnchoring: true,
    })).toBe(false)
  })
})

