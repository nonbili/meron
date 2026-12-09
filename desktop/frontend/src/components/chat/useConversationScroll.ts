import { useConversationView } from './conversationView'
import { createContext, useCallback, useEffect, useLayoutEffect, useMemo, useRef } from 'react'
import { useValue } from '@legendapp/state/react'
import { settings$ } from '../../states/settings'
import { useAutoRead } from './useAutoRead'
import { markMessagesRead } from '../../states/mailFlags'
import { threadView, type SavedScrollAnchor } from '../../states/threadView'
import type { Message } from '../../types'
import {
  ANCHOR_GAP_PX,
  anchorScrollTop,
  collectManualUnreadIds,
  COMPOSER_OVERLAP_VAR,
  isAtBottom,
  isMessageRead,
  isUserScroll,
  OPEN_ANCHOR_WINDOW_MS,
  pinnedScrollTop,
  resolveOpenScroll,
  resolveResizeScrollTop,
  scrollReleasesPin,
  type ScrollAnchor,
  type ScrollMetrics,
  visibleBounds,
} from './conversationScroll'

/** How long an assignment of ours waits for its scroll event before we stop
 *  expecting one. Long enough to outlast a frame, short enough that a reader
 *  scrolling right after is not mistaken for it. */
const OWN_SCROLL_WINDOW_MS = 150

/** The message at the top of the viewport and how far into it the view has
 *  scrolled — a position that survives bodies growing from placeholder size. */
function readScrollAnchor(container: HTMLElement): ScrollAnchor | null {
  const elements = Array.from(container.querySelectorAll<HTMLElement>('[data-message-id]'))
  let anchor: HTMLElement | null = null
  for (const element of elements) {
    if (element.offsetTop - container.offsetTop > container.scrollTop) break
    anchor = element
  }
  // Scrolled above the first message (the load-earlier row): anchor to it
  // anyway, with the negative offset that puts it back below the top edge.
  anchor ??= elements[0] ?? null
  if (!anchor?.dataset.messageId) return null
  return {
    messageId: anchor.dataset.messageId,
    offset: container.scrollTop - (anchor.offsetTop - container.offsetTop),
  }
}

function readScrollMetrics(container: HTMLElement): ScrollMetrics {
  return {
    scrollTop: container.scrollTop,
    scrollHeight: container.scrollHeight,
    clientHeight: container.clientHeight,
  }
}

// Owns the conversation scroll container and all of its positioning behaviour:
// restoring scroll when returning to a thread, autoscrolling on new messages,
// jumping to the first unread on open, and marking rendered messages read as they
// scroll past. Returns the refs the message list wires up plus the scroll
// handler. `unreadKey` changes whenever any message's unread flag flips.
export function useConversationScroll(
  activeThreadId: string,
  messages: Message[],
  activeTab: string,
  unreadKey: string,
) {
  const { state: thread$, active: viewActive, scope: viewScope } = useConversationView()
  const viewKey = viewScope || activeThreadId
  const viewActiveRef = useRef(viewActive)
  viewActiveRef.current = viewActive
  const scrollRef = useRef<HTMLDivElement | null>(null)
  const bottomAnchorRef = useRef<HTMLDivElement | null>(null)
  const messagesWrapperRef = useRef<HTMLDivElement | null>(null)
  // Content height as of the last position we know the reader's view was
  // measured against — their own scrolling, or our own anchoring. A message
  // arriving is judged against this rather than against the height it just
  // created, so following the thread does not depend on the new message being
  // shorter than the stick distance.
  const viewedScrollHeightRef = useRef(0)
  const markingMessageIdsRef = useRef(new Set<string>())
  // The messages as of the last render, so saving a position on the way out of
  // a thread can tell whether the list still shows that thread.
  const messagesRef = useRef(messages)
  messagesRef.current = messages
  // Thread we've already done the one-time open positioning for, and the message
  // count at the last positioning — used to tell "thread opened" / "new message
  // arrived" apart from "read state changed" so we don't yank the user's scroll.
  const positionedThreadRef = useRef('')
  const messageCountRef = useRef(0)
  const newestMessageIdRef = useRef('')
  // Message the last positioning landed on. While set, the ResizeObserver below
  // re-anchors to it (instead of snapping to the bottom) so bodies growing from
  // their placeholder height don't push it out of view. Thread-open and direct-
  // jump pins expire after settling; an explicitly expanded message stays pinned
  // until the reader scrolls because its frame and images can finish much later.
  const pinnedRef = useRef<(ScrollAnchor & { persistent: boolean }) | null>(null)
  const pinReleaseTimerRef = useRef(0)

  // Last position we assigned ourselves, so scroll events we caused can be told
  // apart from the reader's — see isUserScroll.
  const expectedScrollTopRef = useRef<number | null>(null)
  // Whether an assignment of ours is still waiting for its scroll event. The
  // position check above is not enough on its own: a container still settling
  // (a body growing behind the assignment) can report a position we never set,
  // which reads as the reader moving the view and drops the pin — after which
  // the next resize parks the thread at the bottom. A flag rather than a count
  // of outstanding assignments: the browser coalesces several assignments made
  // in one frame into a single scroll event, and a count would then carry the
  // surplus over onto the reader's own scrolling. At most the first event after
  // an assignment is taken as ours, and the timer drops even that when the
  // assignment fired no event at all (setting the position the container
  // already had).
  const ownScrollPendingRef = useRef(false)
  const ownScrollForgetTimerRef = useRef(0)
  // The view as of the last positioning, resize pass or scroll event — what a
  // scroll event is measured against (scrollReleasesPin) and where the reader
  // left the view before a resize (resolveResizeScrollTop).
  const settledGeometryRef = useRef<ScrollMetrics | null>(null)

  const applyScrollTop = useCallback((container: HTMLElement, scrollTop: number) => {
    const previousScrollTop = container.scrollTop
    container.scrollTop = scrollTop
    viewedScrollHeightRef.current = container.scrollHeight
    settledGeometryRef.current = readScrollMetrics(container)
    // Read it back: the browser clamps to the scrollable range, and the clamped
    // value is what the scroll event will report.
    expectedScrollTopRef.current = container.scrollTop
    // Assigning the current (or effectively identical) position fires no event.
    // Do not repeatedly extend the ownership window while a pinned resize keeps
    // resolving to the same place, or the reader's first scroll can be swallowed.
    if (isUserScroll(container.scrollTop, previousScrollTop)) {
      ownScrollPendingRef.current = true
      window.clearTimeout(ownScrollForgetTimerRef.current)
      ownScrollForgetTimerRef.current = window.setTimeout(() => {
        ownScrollPendingRef.current = false
      }, OWN_SCROLL_WINDOW_MS)
    }
  }, [])

  // Same bookkeeping for the message list's own repositioning (holding the view
  // still while older history is prepended): without it that assignment reads as
  // the reader scrolling and drops the anchor.
  const setScrollTop = useCallback(
    (scrollTop: number) => {
      const container = scrollRef.current
      if (viewActiveRef.current && container) applyScrollTop(container, scrollTop)
    },
    [applyScrollTop],
  )

  // Browser scroll anchoring is set up to hold the bottom of the thread (see
  // .message-scroll-anchor), which is the opposite of what a pin wants: a body
  // growing above that anchor drags the view down, and the scroll event the
  // browser produces looks exactly like the reader moving the view, so the pin
  // is dropped and the next resize parks the thread at the bottom. While a pin
  // is in force our own re-anchoring is the only positioning allowed.
  const releasePin = useCallback(() => {
    pinnedRef.current = null
    const container = scrollRef.current
    if (container) container.style.overflowAnchor = viewActiveRef.current ? '' : 'none'
  }, [])

  const releasePinForUserScroll = useCallback(() => {
    if (pinnedRef.current) releasePin()
  }, [releasePin])

  // The settle window runs from the last time the anchor was applied, not from
  // the first: a body that is still growing keeps it alive. Otherwise the pin
  // can expire mid-expansion — and while the target is out of reach the view
  // sits clamped at the bottom, which the unpinned rule then reads as "the
  // reader is at the bottom" and keeps it there.
  const armPinRelease = useCallback(() => {
    window.clearTimeout(pinReleaseTimerRef.current)
    pinReleaseTimerRef.current = window.setTimeout(releasePin, OPEN_ANCHOR_WINDOW_MS)
  }, [releasePin])

  const pinMessage = useCallback(
    (messageId: string, offset = -ANCHOR_GAP_PX, persistent = false) => {
      pinnedRef.current = { messageId, offset, persistent }
      const container = scrollRef.current
      if (container) container.style.overflowAnchor = 'none'
      window.clearTimeout(pinReleaseTimerRef.current)
      if (!persistent) armPinRelease()
    },
    [armPinRelease],
  )

  useEffect(
    () => () => {
      window.clearTimeout(pinReleaseTimerRef.current)
      window.clearTimeout(ownScrollForgetTimerRef.current)
    },
    [],
  )

  /** Keeps the reader's place through every message expanding or collapsing at
   *  once: called before the change, it pins the message at the top of the
   *  viewport where it is, until the reader scrolls. Collapsing, a position
   *  deep inside that message no longer exists, so its summary is brought to
   *  the top instead. A reader at the end of the thread is reading the newest
   *  message, which no menu action collapses, so that one is held instead:
   *  holding whatever summary line happened to sit at the top would carry a
   *  short thread off to its beginning as everything above the newest opens. */
  const holdTopMessage = useCallback(
    (collapsing: boolean) => {
      const container = scrollRef.current
      if (!container) return
      if (isAtBottom(readScrollMetrics(container))) {
        const elements = container.querySelectorAll<HTMLElement>('[data-message-id]')
        const newest = elements.item(elements.length - 1)
        if (newest?.dataset.messageId) {
          pinMessage(newest.dataset.messageId, container.scrollTop - (newest.offsetTop - container.offsetTop), true)
          return
        }
      }
      const anchor = readScrollAnchor(container)
      if (!anchor) return
      pinMessage(anchor.messageId, collapsing ? Math.min(anchor.offset, -ANCHOR_GAP_PX) : anchor.offset, true)
    },
    [pinMessage],
  )

  /** Keeps one message where it sits on screen until the reader scrolls: for
   *  a change the reader makes to that message, like showing its remote
   *  pictures. Otherwise a thread that fit the view counts as parked at its
   *  end, and the message growing carries the reader off to its bottom. */
  const holdMessage = useCallback(
    (messageId: string) => {
      const container = scrollRef.current
      const element = container?.querySelector<HTMLElement>(`[data-message-id="${CSS.escape(messageId)}"]`)
      if (!container || !element) return
      pinMessage(messageId, container.scrollTop - (element.offsetTop - container.offsetTop), true)
    },
    [pinMessage],
  )

  /** Brings a message's header to the top of the viewport, pinned so a body
   *  still growing from its placeholder height doesn't push it back out of
   *  view. Used when the reader expands a collapsed message: expanding in place
   *  leaves the body wherever the click happened to be, when the point of the
   *  click is to read it from its beginning. */
  const scrollMessageToTop = useCallback(
    (messageId: string) => {
      const container = scrollRef.current
      if (!container) return
      const target = container.querySelector<HTMLElement>(`[data-message-id="${CSS.escape(messageId)}"]`)
      if (!target) return
      // An explicitly expanded message remains authoritative until the reader
      // scrolls. HTML frames and remote images can change height well after the
      // normal thread-open settle window has elapsed.
      pinMessage(messageId, -ANCHOR_GAP_PX, true)
      applyScrollTop(container, anchorScrollTop(target.offsetTop, container.offsetTop))
    },
    [applyScrollTop, pinMessage],
  )

  const pendingScrollMessageId = useValue(thread$.pendingScrollMessageId)
  const pendingOwnSendId = useValue(thread$.pendingOwnSendId)

  // Messages the reader turned unread by hand while the thread was open, and the
  // unread flags of the last render they were derived from. Declared as a layout
  // effect ahead of the positioning ones below so the set is filled before any
  // of them can mark the message read again in the same commit.
  const heldUnreadIdsRef = useRef(new Set<string>())
  const previousUnreadRef = useRef(new Map<string, boolean>())
  const trackedUnreadThreadRef = useRef('')

  useLayoutEffect(() => {
    if (activeThreadId !== trackedUnreadThreadRef.current) {
      trackedUnreadThreadRef.current = activeThreadId
      heldUnreadIdsRef.current.clear()
      previousUnreadRef.current.clear()
    }
    const previous = previousUnreadRef.current
    for (const id of collectManualUnreadIds(messages, previous)) {
      heldUnreadIdsRef.current.add(id)
    }
    for (const message of messages) {
      previous.set(message.id, !!message.unread)
    }
  }, [activeThreadId, messages, unreadKey])

  const saveConversationScroll = useCallback(
    (restoreOnReturn = false) => {
      const container = scrollRef.current
      if (!container || !activeThreadId) return
      const view = threadView(viewKey)
      // Leaving runs after the next thread may already have replaced the list:
      // a view that is empty or shows another thread's messages says nothing
      // about this one, and must not overwrite where the reader left it.
      const anchor = readScrollAnchor(container)
      const anchorMessage = anchor && messagesRef.current.find((message) => message.id === anchor.messageId)
      if (anchor && anchorMessage?.thread_id === activeThreadId) {
        view.scroll = { ...anchor, atBottom: isAtBottom(readScrollMetrics(container)) }
      }
      if (restoreOnReturn && view.scroll) view.restoreScroll = true
    },
    [activeThreadId, viewKey],
  )

  // The unread messages the reader has read as the view stands now, or null
  // when nobody is looking at it.
  const readableMessageIds = useCallback((): string[] | null => {
    const container = scrollRef.current
    if (!viewActive || !container || !activeThreadId) return null
    // Mail arriving in the open thread while the window sits in the background
    // has not been seen yet; the focus listener below catches up on return.
    if (document.visibilityState === 'hidden' || !document.hasFocus()) return null
    const hasUnread = messages.some((message) => message.thread_id === activeThreadId && message.unread)
    if (!hasUnread) return []
    // A message whose body is still loading (or failed to) shows only a short
    // placeholder, which fits the viewport without having been read. It is
    // marked once the body arrives and resizes the list.
    const bodyMissingIds = new Set(messages.filter((message) => message.body_missing).map((message) => message.id))

    // Messages behind the floating composer are not in view yet.
    const containerRect = visibleBounds(
      container.getBoundingClientRect(),
      parseFloat(getComputedStyle(container).getPropertyValue(COMPOSER_OVERLAP_VAR)) || 0,
    )
    const isVisible = (element: HTMLElement) => {
      const rect = element.getBoundingClientRect()
      return rect.top < containerRect.bottom && rect.bottom > containerRect.top
    }
    const isRead = (element: HTMLElement) => isMessageRead(element.getBoundingClientRect(), containerRect)

    // "Mark as unread" on a message the reader is looking at would otherwise be
    // undone by the very next scroll or body resize. Hold off until it leaves
    // the viewport, after which reading it again marks it read as usual.
    for (const id of heldUnreadIdsRef.current) {
      const element = container.querySelector<HTMLElement>(`[data-message-id="${CSS.escape(id)}"]`)
      if (!element || !isVisible(element)) heldUnreadIdsRef.current.delete(id)
    }

    return Array.from(container.querySelectorAll<HTMLElement>('[data-unread="true"]'))
      .filter(isRead)
      .map((element) => element.dataset.messageId)
      .filter(
        (id): id is string =>
          !!id && !bodyMissingIds.has(id) && !markingMessageIdsRef.current.has(id) && !heldUnreadIdsRef.current.has(id),
      )
  }, [viewActive, activeThreadId, messages])

  const markRead = useCallback(
    (ids: string[]) => {
      if (!activeThreadId) return
      for (const id of ids) {
        markingMessageIdsRef.current.add(id)
      }
      void markMessagesRead(activeThreadId, ids).catch((error) => {
        for (const id of ids) {
          markingMessageIdsRef.current.delete(id)
        }
        console.error('Failed to mark visible messages read:', error)
      })
    },
    [activeThreadId],
  )

  const markAsReadAfter = useValue(settings$.markAsReadAfter)
  const maybeMarkRead = useAutoRead(
    viewActive && activeTab === '' && activeThreadId ? JSON.stringify([viewKey, activeThreadId]) : '',
    markAsReadAfter,
    readableMessageIds,
    markRead,
  )

  const handleConversationScroll = useCallback(() => {
    if (!viewActiveRef.current) return
    const container = scrollRef.current
    const ours = ownScrollPendingRef.current
    ownScrollPendingRef.current = false
    // The reader moving the view — including by dragging the scrollbar, which
    // dispatches no mouse events here — outranks the pin.
    const metrics = container ? readScrollMetrics(container) : null
    if (
      metrics &&
      pinnedRef.current &&
      !ours &&
      scrollReleasesPin({
        persistent: pinnedRef.current.persistent,
        metrics,
        expectedScrollTop: expectedScrollTopRef.current,
        settledGeometry: settledGeometryRef.current,
      })
    ) {
      releasePin()
    }
    if (metrics) settledGeometryRef.current = metrics
    if (container) viewedScrollHeightRef.current = container.scrollHeight
    saveConversationScroll()
    maybeMarkRead()
  }, [maybeMarkRead, releasePin, saveConversationScroll])

  useLayoutEffect(() => {
    const container = scrollRef.current
    if (container) container.style.overflowAnchor = !viewActive || pinnedRef.current ? 'none' : ''
  }, [viewActive])

  useLayoutEffect(() => {
    return () => {
      saveConversationScroll(true)
    }
  }, [saveConversationScroll])

  useEffect(() => {
    markingMessageIdsRef.current.clear()
  }, [activeThreadId, unreadKey])

  // Back in the window: mark what is on screen now, including anything that
  // arrived while it was in the background. Leaving it cancels any message
  // still waiting out its mark-as-read delay.
  useEffect(() => {
    if (activeTab !== '') return
    const onFocusChange = () => maybeMarkRead()
    window.addEventListener('focus', onFocusChange)
    window.addEventListener('blur', onFocusChange)
    document.addEventListener('visibilitychange', onFocusChange)
    return () => {
      window.removeEventListener('focus', onFocusChange)
      window.removeEventListener('blur', onFocusChange)
      document.removeEventListener('visibilitychange', onFocusChange)
    }
  }, [activeTab, maybeMarkRead])

  // Attach before paint and before child HtmlFrame effects begin reporting their
  // measured heights. On a cold open, attaching in a passive effect can miss the
  // first placeholder-to-content resize and leave a fully read thread at the top
  // instead of keeping its initial newest-message anchor.
  useLayoutEffect(() => {
    const container = scrollRef.current
    const wrapper = messagesWrapperRef.current
    if (activeTab !== '' || !container || !wrapper || !activeThreadId) return

    settledGeometryRef.current = readScrollMetrics(container)

    const observer = new ResizeObserver(() => {
      const pin = pinnedRef.current
      const pinned = pin
        ? container.querySelector<HTMLElement>(`[data-message-id="${CSS.escape(pin.messageId)}"]`)
        : null
      const scrollTop = resolveResizeScrollTop({
        metrics: readScrollMetrics(container),
        previous: settledGeometryRef.current ?? readScrollMetrics(container),
        containerOffsetTop: container.offsetTop,
        pinned: pinned && pin ? { offsetTop: pinned.offsetTop, offset: pin.offset } : null,
      })
      if (scrollTop !== null) {
        applyScrollTop(container, scrollTop)
      }
      if (pinned && !pin?.persistent) armPinRelease()
      viewedScrollHeightRef.current = container.scrollHeight
      settledGeometryRef.current = readScrollMetrics(container)
      maybeMarkRead()
    })

    observer.observe(wrapper)
    return () => observer.disconnect()
  }, [activeTab, activeThreadId, messages, applyScrollTop, armPinRelease, maybeMarkRead])

  useLayoutEffect(() => {
    const container = scrollRef.current
    if (activeTab !== '' || !container || !activeThreadId || messages.length === 0) return
    if (messages.some((message) => message.thread_id !== activeThreadId)) return

    // The reader's own send, consumed exactly once like the jump below. A
    // bubble that is not here — its send was aborted, or the reader has moved
    // to another thread — has nothing to follow.
    let ownSend = false
    if (pendingOwnSendId) {
      thread$.pendingOwnSendId.set('')
      ownSend = !!container.querySelector(`[data-message-id="${CSS.escape(pendingOwnSendId)}"]`)
    }

    // A direct jump (for example, from starred items or shared media): scroll
    // to the requested message and flash its ring.
    // Consumed exactly once; if the message isn't in the loaded page (older than
    // the first page), fall through to the normal open positioning.
    if (pendingScrollMessageId) {
      thread$.pendingScrollMessageId.set('')
      const target = container.querySelector<HTMLElement>(`[data-message-id="${CSS.escape(pendingScrollMessageId)}"]`)
      if (target) {
        positionedThreadRef.current = activeThreadId
        messageCountRef.current = messages.length
        newestMessageIdRef.current = messages[messages.length - 1]?.id ?? ''
        threadView(viewKey).restoreScroll = false
        pinMessage(pendingScrollMessageId)
        applyScrollTop(container, anchorScrollTop(target.offsetTop, container.offsetTop))
        thread$.flashMessageId.set(pendingScrollMessageId)
        window.setTimeout(() => {
          if (thread$.flashMessageId.peek() === pendingScrollMessageId) {
            thread$.flashMessageId.set('')
          }
        }, OPEN_ANCHOR_WINDOW_MS)
        maybeMarkRead()
        return
      }
    }

    const isNewThread = positionedThreadRef.current !== activeThreadId
    // Only a new newest message is mail arriving. Older history prepended by
    // scrolling towards the top grows the count too, and following it would
    // throw the reader who just scrolled up back to the bottom.
    const newestMessageId = messages[messages.length - 1]?.id ?? ''
    const grew = messages.length > messageCountRef.current && newestMessageId !== newestMessageIdRef.current
    messageCountRef.current = messages.length
    newestMessageIdRef.current = newestMessageId
    let savedAnchor: SavedScrollAnchor | null = null
    let savedScrollTop: number | null = null
    const view = threadView(viewKey)
    if (view.restoreScroll) {
      view.restoreScroll = false
      savedAnchor = view.scroll
      const saved = savedAnchor
        ? container.querySelector<HTMLElement>(`[data-message-id="${CSS.escape(savedAnchor.messageId)}"]`)
        : null
      savedScrollTop =
        saved && savedAnchor ? pinnedScrollTop(saved.offsetTop, container.offsetTop, savedAnchor.offset) : null
    }

    const hasUnread = messages.some((message) => message.unread)
    const firstUnread = hasUnread ? container.querySelector<HTMLElement>('[data-unread="true"]') : null
    const messageElements = container.querySelectorAll<HTMLElement>('[data-message-id]')
    const lastMessage = messageElements.item(messageElements.length - 1)

    const plan = resolveOpenScroll({
      isNewThread,
      grew,
      ownSend,
      savedScrollTop,
      savedAtBottom: savedAnchor?.atBottom ?? false,
      metrics: readScrollMetrics(container),
      previousScrollHeight: viewedScrollHeightRef.current,
      containerOffsetTop: container.offsetTop,
      hasUnread,
      firstUnreadOffsetTop: firstUnread ? firstUnread.offsetTop : null,
      lastMessageOffsetTop: lastMessage ? lastMessage.offsetTop : null,
    })
    // Only a pass that actually positioned counts as done. Bailing out because
    // the unread message is not in the DOM yet must leave the thread open for
    // another try, or the view stays wherever the previous thread left it.
    if (isNewThread && plan.scrollTop !== null) {
      positionedThreadRef.current = activeThreadId
    }
    if (plan.pin === 'unread' && firstUnread?.dataset.messageId) {
      pinMessage(firstUnread.dataset.messageId)
    } else if (plan.pin === 'last' && lastMessage?.dataset.messageId) {
      pinMessage(lastMessage.dataset.messageId)
    } else if (plan.pin === 'restore' && savedAnchor) {
      pinMessage(savedAnchor.messageId, savedAnchor.offset)
    } else if (plan.scrollTop !== null && pinnedRef.current) {
      // A plan that positions without an anchor is authoritative, so an older
      // pin has to go: the persistent one an expanded message leaves behind
      // outlives a trip to the full editor, and the first resize after the
      // reply lands would pull the view straight back off it.
      releasePin()
    }
    if (plan.scrollTop !== null) {
      applyScrollTop(container, plan.scrollTop)
    }
    // Only a positioning pass marks read. A bare read-state change must not:
    // it is what "mark as unread" produces, and marking there would undo it
    // before the reader sees anything happen.
    if (isNewThread || savedScrollTop !== null) {
      maybeMarkRead()
    }
  }, [
    activeTab,
    activeThreadId,
    messages.length,
    unreadKey,
    maybeMarkRead,
    pendingScrollMessageId,
    pendingOwnSendId,
    pinMessage,
    releasePin,
    applyScrollTop,
  ])

  useEffect(() => {
    if (viewActive) maybeMarkRead()
  }, [viewActive, maybeMarkRead])

  return useMemo(
    () => ({
      scrollRef,
      bottomAnchorRef,
      messagesWrapperRef,
      handleConversationScroll,
      maybeMarkRead,
      setScrollTop,
      scrollMessageToTop,
      holdTopMessage,
      holdMessage,
      releasePinForUserScroll,
    }),
    [
      handleConversationScroll,
      maybeMarkRead,
      setScrollTop,
      scrollMessageToTop,
      holdTopMessage,
      holdMessage,
      releasePinForUserScroll,
    ],
  )
}

export type ConversationScroll = ReturnType<typeof useConversationScroll>

// The open conversation's scroll controller, provided by MessagePane. These are
// callbacks bound to the scroll container's refs, so they travel by context
// rather than through thread$. Null outside a conversation pane.
export const ConversationScrollContext = createContext<ConversationScroll | null>(null)

// Just releasePinForUserScroll, for the message bodies. It never changes
// identity, whereas the controller above is rebuilt as messages change — bodies
// subscribed to that would re-render with every one.
export const ConversationScrollIntentContext = createContext<(() => void) | undefined>(undefined)

// Just holdMessage, for controls inside a message (the remote content menu).
// Stable for the same reason.
export const ConversationHoldContext = createContext<((messageId: string) => void) | undefined>(undefined)
