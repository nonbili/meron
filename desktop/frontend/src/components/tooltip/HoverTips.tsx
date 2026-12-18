import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'

/** Default delay before a pointer-hovered tooltip appears. */
const DEFAULT_DELAY_MS = 500
const TIP_MAX_WIDTH = 280
/** Where a control's `title` waits while its tip is active, so the native one stays away. */
const HELD = 'data-hover-tip'
/** Names the ARIA attribute put in to stand for a held `title`, to take it out again. */
const STANDS_IN = 'data-hover-tip-aria'
/** Gap between the anchor and its tip, and the least room kept from the window's edge. */
const GAP = 6
const MARGIN = 8
/** Anchors wider or taller than these use the pointer position so the tip stays near the cursor. */
const WIDE_ANCHOR = 320
const TALL_ANCHOR = 120
/** Below this room on either side, the tip goes over the control's visible part instead. */
const MIN_ROOM = 32

type AnchorRect = {
  left: number
  right: number
  top: number
  bottom: number
  width: number
  height: number
  /** For a `right` tip: the right edge of the control's `data-tooltip-anchor` tile, not its box. */
  contentRight?: number
}
/** `right` sets a tip beside its control, as for the side rail's icons. */
type Side = 'auto' | 'right'
type Tip = { text: string; rect: AnchorRect; side: Side; pointerX?: number; pointerY?: number }
type Place = { x: number; y: number; maxHeight?: number }
type Source = 'pointer' | 'focus'

function isExcluded(target: Element): boolean {
  if (target instanceof HTMLElement && target.isContentEditable) return true
  return !!target.closest('[contenteditable]:not([contenteditable="false"]), .ProseMirror, [data-no-hover-tip]')
}

function findTitledElement(target: EventTarget | null): HTMLElement | null {
  if (!(target instanceof Element) || isExcluded(target)) return null
  const el = target.closest<HTMLElement>(`[title], [${HELD}]`)
  if (!el || isExcluded(el)) return null
  if (el.tagName === 'IFRAME') return null
  if (el.matches(':disabled')) return null
  // An explicit empty title="" is a suppression boundary (e.g. a control with
  // its own custom preview card): don't show a tip and don't climb to an ancestor.
  if (!el.hasAttribute(HELD) && el.getAttribute('title') === '') return null
  return el
}

function getDelay(el: HTMLElement): number {
  const raw = el.closest<HTMLElement>('[data-tooltip-delay]')?.getAttribute('data-tooltip-delay')
  if (raw != null) {
    const parsed = Number(raw)
    if (Number.isFinite(parsed) && parsed >= 0) return parsed
  }
  return DEFAULT_DELAY_MS
}

function getSide(el: HTMLElement): Side {
  return el.closest('[data-tooltip-side]')?.getAttribute('data-tooltip-side') === 'right' ? 'right' : 'auto'
}

function readRect(el: HTMLElement, side: Side = 'auto'): AnchorRect {
  const r = el.getBoundingClientRect()
  const rect: AnchorRect = {
    left: r.left,
    right: r.right,
    top: r.top,
    bottom: r.bottom,
    width: r.width,
    height: r.height,
  }
  if (side === 'right') {
    // A rail item spans the rail, wider than its tile: the gap is kept from
    // the tile, so every tip in the rail starts in the same column whether
    // or not a badge sticks out past its tile.
    const tile = el.matches('[data-tooltip-anchor]') ? el : el.querySelector<HTMLElement>('[data-tooltip-anchor]')
    if (tile && tile !== el) rect.contentRight = tile.getBoundingClientRect().right
  }
  return rect
}

/** Whether the middle of el is on screen and not clipped by a scroll container. */
function isOnScreen(el: HTMLElement): boolean {
  const r = el.getBoundingClientRect()
  const x = r.left + r.width / 2
  const y = r.top + r.height / 2
  if (x < 0 || y < 0 || x > window.innerWidth || y > window.innerHeight) return false
  if (typeof document.elementFromPoint !== 'function') return true
  const hit = document.elementFromPoint(x, y)
  return !hit || el.contains(hit)
}

/**
 * Document-level tooltip manager for native `title` attributes across the app,
 * including portals and dialogs. Styled with Meron's theme tokens so tooltips
 * stay readable and consistent regardless of the OS/GTK theme.
 *
 * The tip lets the pointer through, so it never covers a control the pointer
 * moves on to. Escape hides it without consuming the key, so the composer,
 * menu or dialog underneath still gets it.
 *
 * Disabled buttons (which don't fire pointer events reliably in some engines)
 * and separate-document iframes keep their native tooltips.
 */
export function HoverTips() {
  const [tip, setTip] = useState<Tip | null>(null)
  const tipVisible = tip !== null
  const tipRef = useRef<HTMLSpanElement>(null)
  const tipVisibleRef = useRef(false)
  tipVisibleRef.current = tipVisible

  const activeRef = useRef<HTMLElement | null>(null)
  const activeSourceRef = useRef<Source | null>(null)
  const hoveredRef = useRef<HTMLElement | null>(null)
  const focusedRef = useRef<HTMLElement | null>(null)
  const dismissedHoverRef = useRef<HTMLElement | null>(null)
  const dismissedFocusRef = useRef<HTMLElement | null>(null)

  const showTimerRef = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const attrObserverRef = useRef<MutationObserver | null>(null)
  const removalObserverRef = useRef<MutationObserver | null>(null)
  const resizeObserverRef = useRef<ResizeObserver | null>(null)
  const pointerRef = useRef<{ x: number; y: number }>({ x: 0, y: 0 })
  const lastPointerTypeRef = useRef<string>('mouse')

  const clearShowTimer = () => {
    clearTimeout(showTimerRef.current)
    showTimerRef.current = undefined
  }

  const isDismissed = (el: HTMLElement, via: Source) =>
    via === 'focus' ? dismissedFocusRef.current === el : dismissedHoverRef.current === el

  const dismiss = () => {
    clearShowTimer()
    const active = activeRef.current
    if (active && hoveredRef.current !== active && focusedRef.current !== active) {
      deactivate()
      return
    }
    if (active) {
      if (focusedRef.current === active) dismissedFocusRef.current = active
      if (hoveredRef.current === active) dismissedHoverRef.current = active
    }
    setTip(null)
  }

  const clearStandIn = (el: HTMLElement, expected: string | null) => {
    const standIn = el.getAttribute(STANDS_IN)
    if (!standIn) return
    if (expected === null || el.getAttribute(standIn) === expected) {
      el.removeAttribute(standIn)
    }
    el.removeAttribute(STANDS_IN)
  }

  const hold = (el: HTMLElement) => {
    const title = el.getAttribute('title')
    if (title === null || title === '') return
    const previous = el.getAttribute(HELD)
    el.setAttribute(HELD, title)
    // Set title="" rather than removing it: suppresses both this element's
    // and any ancestor's native tooltip, and lets MutationObserver detect
    // when React removes a conditional title attribute.
    el.setAttribute('title', '')
    attrObserverRef.current?.takeRecords()
    // A title names an icon-only control, and describes one with a name (its
    // text or label): keep that for screen readers while the title is held,
    // unless the existing label or visible text already repeats the title.
    let standIn = el.getAttribute(STANDS_IN)
    if (standIn && el.getAttribute(standIn) !== previous) {
      // React set that attribute itself meanwhile: it is React's now, to keep.
      el.removeAttribute(STANDS_IN)
      return
    }
    if (!standIn) {
      const existingLabel = el.getAttribute('aria-label')?.trim()
      const visibleText = el.textContent?.trim()
      const trimmedTitle = title.trim()
      if (existingLabel === trimmedTitle || visibleText === trimmedTitle) return
      const named = el.hasAttribute('aria-label') || el.hasAttribute('aria-labelledby') || !!visibleText
      const described = el.hasAttribute('aria-description') || el.hasAttribute('aria-describedby')
      standIn = !named ? 'aria-label' : !described ? 'aria-description' : null
      if (!standIn) return
      el.setAttribute(STANDS_IN, standIn)
    }
    el.setAttribute(standIn, title)
  }

  const release = (el: HTMLElement) => {
    const held = el.getAttribute(HELD)
    el.removeAttribute(HELD)
    if (held !== null && el.getAttribute('title') === '') {
      el.setAttribute('title', held)
      attrObserverRef.current?.takeRecords()
    }
    clearStandIn(el, held)
  }

  const disconnectObservers = () => {
    attrObserverRef.current?.disconnect()
    attrObserverRef.current = null
    removalObserverRef.current?.disconnect()
    removalObserverRef.current = null
    resizeObserverRef.current?.disconnect()
    resizeObserverRef.current = null
  }

  const buildTip = (el: HTMLElement, via: Source): Tip | null => {
    const text = el.getAttribute(HELD)
    if (!text || !el.isConnected) return null
    const side = getSide(el)
    const rect = readRect(el, side)
    return via === 'pointer'
      ? { text, rect, side, pointerX: pointerRef.current.x, pointerY: pointerRef.current.y }
      : { text, rect, side }
  }

  const scheduleShow = (el: HTMLElement, delay: number, via: Source) => {
    clearShowTimer()
    const showNow = () => {
      showTimerRef.current = undefined
      if (activeRef.current !== el || isDismissed(el, via)) return
      // A focused control scrolled out of sight shows its tip when a scroll
      // brings it back (onScroll), not over whatever covers it now.
      if (via === 'focus' && !isOnScreen(el)) return
      hold(el)
      const next = buildTip(el, via)
      if (next) setTip(next)
    }
    if (delay <= 0) {
      showNow()
    } else {
      showTimerRef.current = setTimeout(showNow, delay)
    }
  }

  const deactivate = () => {
    clearShowTimer()
    const active = activeRef.current
    // Flush any synchronous title mutation (e.g. app setting title="" right
    // before switching focus/hover) before disconnecting, so release() won't
    // overwrite an explicit empty/removed title with the stale held value.
    const pending = attrObserverRef.current?.takeRecords()
    if (active && pending && pending.length > 0) {
      const next = active.getAttribute('title')
      if (next === null || next === '') {
        const prev = active.getAttribute(HELD)
        active.removeAttribute(HELD)
        clearStandIn(active, prev)
      }
    }
    disconnectObservers()
    if (active) release(active)
    activeRef.current = null
    activeSourceRef.current = null
    setTip(null)
  }

  const observeAncestors = (observer: MutationObserver, el: HTMLElement) => {
    observer.disconnect()
    for (let parent = el.parentNode; parent; parent = parent.parentNode) {
      observer.observe(parent, { childList: true })
    }
  }

  const attachObservers = (el: HTMLElement) => {
    disconnectObservers()

    const attrObserver = new MutationObserver(() => {
      if (activeRef.current !== el) return
      if (!el.isConnected) {
        if (hoveredRef.current === el) hoveredRef.current = null
        if (focusedRef.current === el) focusedRef.current = null
        deactivate()
        settleAfterLeave()
        return
      }
      const next = el.getAttribute('title')
      if (next === null || next === '') {
        // React removed or cleared the title while we held it.
        const prev = el.getAttribute(HELD)
        el.removeAttribute(HELD)
        clearStandIn(el, prev)
        clearShowTimer()
        setTip(null)
        if (hoveredRef.current !== el && focusedRef.current !== el) {
          deactivate()
          settleAfterLeave()
        }
        return
      }
      hold(el)
      const via = activeSourceRef.current ?? 'pointer'
      if (isDismissed(el, via)) return
      if (tipVisibleRef.current) {
        const updated = buildTip(el, via)
        if (updated) setTip(updated)
      } else {
        scheduleShow(el, via === 'focus' ? 0 : getDelay(el), via)
      }
    })
    attrObserver.observe(el, { attributes: true, attributeFilter: ['title'] })
    attrObserverRef.current = attrObserver

    const removalObserver = new MutationObserver(() => {
      if (activeRef.current !== el) return
      if (!el.isConnected) {
        if (hoveredRef.current === el) hoveredRef.current = null
        if (focusedRef.current === el) focusedRef.current = null
        deactivate()
        settleAfterLeave()
      } else {
        // Refresh the observed chain in case the active element was reparented.
        observeAncestors(removalObserver, el)
      }
    })
    observeAncestors(removalObserver, el)
    removalObserverRef.current = removalObserver

    if (typeof ResizeObserver !== 'undefined') {
      const resizeObserver = new ResizeObserver(() => {
        if (activeRef.current !== el || !tipVisibleRef.current) return
        const via = activeSourceRef.current ?? 'pointer'
        const updated = buildTip(el, via)
        if (updated) setTip(updated)
      })
      resizeObserver.observe(el)
      resizeObserverRef.current = resizeObserver
    }
  }

  const activate = (el: HTMLElement, delay: number, via: Source, fresh = false) => {
    if (fresh) {
      if (via === 'focus') dismissedFocusRef.current = null
      else dismissedHoverRef.current = null
    }
    if (el === activeRef.current) {
      const prevSource = activeSourceRef.current
      activeSourceRef.current = via
      hold(el)
      // A timer started for the other source must not show the tip for this one.
      if (prevSource !== via) clearShowTimer()
      if (isDismissed(el, via)) {
        setTip(null)
        return
      }
      if (tipVisibleRef.current) {
        // Placed from the pointer for a hover, from the control for focus.
        if (prevSource !== via) {
          const updated = buildTip(el, via)
          if (updated) setTip(updated)
        }
        return
      }
      if (via === 'focus' && (fresh || prevSource !== 'focus')) {
        scheduleShow(el, 0, 'focus')
      } else if (via === 'pointer' && (fresh || prevSource !== 'pointer')) {
        scheduleShow(el, delay, 'pointer')
      }
      return
    }
    deactivate()
    activeRef.current = el
    activeSourceRef.current = via
    // Attach observers synchronously before returning from capture-phase
    // mouseover so any bubble-phase React onMouseOver title change is caught.
    attachObservers(el)
    hold(el)
    if (!isDismissed(el, via)) {
      scheduleShow(el, delay, via)
    }
  }

  const settleAfterLeave = () => {
    const hovered = hoveredRef.current && hoveredRef.current.isConnected ? hoveredRef.current : null
    const focused = focusedRef.current && focusedRef.current.isConnected ? focusedRef.current : null
    hoveredRef.current = hovered
    focusedRef.current = focused

    if (hovered) {
      activate(hovered, getDelay(hovered), 'pointer', false)
    } else if (focused) {
      activate(focused, 0, 'focus', false)
    } else {
      deactivate()
    }
  }

  // Document-level event delegation covers the whole app including portals.
  useEffect(() => {
    const onPointerType = (e: PointerEvent) => {
      lastPointerTypeRef.current = e.pointerType
    }
    const onMouseOver = (e: MouseEvent) => {
      if (lastPointerTypeRef.current === 'touch') return
      pointerRef.current = { x: e.clientX, y: e.clientY }
      const el = findTitledElement(e.target)
      const fresh = el !== hoveredRef.current
      if (fresh) dismissedHoverRef.current = null
      hoveredRef.current = el
      if (el) {
        activate(el, getDelay(el), 'pointer', fresh)
      } else if (activeRef.current && activeSourceRef.current === 'pointer') {
        settleAfterLeave()
      }
    }
    const onMouseMove = (e: MouseEvent) => {
      if (lastPointerTypeRef.current === 'touch') return
      pointerRef.current = { x: e.clientX, y: e.clientY }
      if (activeRef.current && activeSourceRef.current === 'pointer') hold(activeRef.current)
    }
    const onMouseOut = (e: MouseEvent) => {
      const to = e.relatedTarget
      if (!hoveredRef.current) return
      if (to instanceof Node && hoveredRef.current.contains(to)) return
      const leaving = hoveredRef.current
      hoveredRef.current = null
      if (dismissedHoverRef.current === leaving) dismissedHoverRef.current = null
      settleAfterLeave()
    }
    const onFocusIn = (e: FocusEvent) => {
      if (!(e.target instanceof Element) || !e.target.matches(':focus-visible')) return
      const el = findTitledElement(e.target)
      focusedRef.current = el
      if (el) activate(el, 0, 'focus', true)
    }
    const onFocusOut = (e: FocusEvent) => {
      if (!focusedRef.current) return
      const to = e.relatedTarget
      if (to instanceof Node && focusedRef.current.contains(to)) return
      const leaving = focusedRef.current
      focusedRef.current = null
      if (dismissedFocusRef.current === leaving) dismissedFocusRef.current = null
      if (activeSourceRef.current === 'focus') settleAfterLeave()
    }
    const onDismiss = () => dismiss()
    // A hover tip goes with a scroll: its control moves out from under the
    // pointer. A focus tip stays with its control (the position sync below
    // follows it) while the control can be seen: tabbing to a control scrolls
    // it into view, and that scroll must not dismiss the tip it just opened.
    const onScroll = (e: Event) => {
      const el = activeRef.current
      if (!el) return
      if (activeSourceRef.current !== 'focus') {
        // Only a scroll that moves the control: the conversation pane loading
        // more messages leaves a thread-list control where it was.
        const scroller = e.target
        // The page itself scrolls through the document or window, not an element.
        if (!(scroller instanceof Element) || scroller.contains(el)) {
          dismiss()
        }
        return
      }
      if (isDismissed(el, 'focus')) return
      if (!isOnScreen(el)) {
        clearShowTimer()
        setTip(null)
      } else if (!tipVisibleRef.current) {
        const next = buildTip(el, 'focus')
        if (next) setTip(next)
      }
    }
    // Not an Escape layer (useEscapeKey): that would swallow the key, and a tip
    // the user isn't looking at would keep Escape from the composer or dialog.
    const onKeyDown = (e: KeyboardEvent) => {
      // A pending tip too: it must not open after the Escape.
      if (e.key === 'Escape' && (tipVisibleRef.current || showTimerRef.current !== undefined)) dismiss()
    }
    const onWindowBlur = () => {
      hoveredRef.current = null
      focusedRef.current = null
      dismissedHoverRef.current = null
      dismissedFocusRef.current = null
      deactivate()
    }

    document.addEventListener('pointerdown', onPointerType, true)
    document.addEventListener('pointermove', onPointerType, true)
    document.addEventListener('pointerover', onPointerType, true)
    document.addEventListener('mouseover', onMouseOver, true)
    document.addEventListener('mousemove', onMouseMove, true)
    document.addEventListener('mouseout', onMouseOut, true)
    document.addEventListener('focusin', onFocusIn, true)
    document.addEventListener('focusout', onFocusOut, true)
    document.addEventListener('mousedown', onDismiss, true)
    document.addEventListener('click', onDismiss, true)
    document.addEventListener('dragstart', onDismiss, true)
    window.addEventListener('keydown', onKeyDown, true)
    window.addEventListener('blur', onWindowBlur)
    window.addEventListener('resize', onDismiss)
    window.addEventListener('scroll', onScroll, true)

    return () => {
      document.removeEventListener('pointerdown', onPointerType, true)
      document.removeEventListener('pointermove', onPointerType, true)
      document.removeEventListener('pointerover', onPointerType, true)
      document.removeEventListener('mouseover', onMouseOver, true)
      document.removeEventListener('mousemove', onMouseMove, true)
      document.removeEventListener('mouseout', onMouseOut, true)
      document.removeEventListener('focusin', onFocusIn, true)
      document.removeEventListener('focusout', onFocusOut, true)
      document.removeEventListener('mousedown', onDismiss, true)
      document.removeEventListener('click', onDismiss, true)
      document.removeEventListener('dragstart', onDismiss, true)
      window.removeEventListener('keydown', onKeyDown, true)
      window.removeEventListener('blur', onWindowBlur)
      window.removeEventListener('resize', onDismiss)
      window.removeEventListener('scroll', onScroll, true)
      hoveredRef.current = null
      focusedRef.current = null
      dismissedHoverRef.current = null
      dismissedFocusRef.current = null
      deactivate()
    }
    // Handlers only touch refs and state setters.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // Track position-only layout shifts (e.g. a row inserted above a focused
  // control) while a tooltip is visible so it stays anchored to its control.
  useEffect(() => {
    if (!tipVisible) return
    let frame = 0
    const syncPosition = () => {
      const el = activeRef.current
      if (!el || !el.isConnected) return
      const next = readRect(el, getSide(el))
      // A tip placed at the pointer on a wide or tall control follows it along.
      const followsPointer =
        activeSourceRef.current === 'pointer' && (next.width > WIDE_ANCHOR || next.height > TALL_ANCHOR)
      const { x, y } = pointerRef.current
      setTip((prev) => {
        if (!prev) return prev
        const r = prev.rect
        const pointerX = followsPointer && prev.pointerX !== undefined ? x : prev.pointerX
        const pointerY = followsPointer && prev.pointerY !== undefined ? y : prev.pointerY
        if (
          r.left === next.left &&
          r.contentRight === next.contentRight &&
          r.top === next.top &&
          r.width === next.width &&
          r.height === next.height &&
          pointerX === prev.pointerX &&
          pointerY === prev.pointerY
        ) {
          return prev
        }
        return { ...prev, rect: next, pointerX, pointerY }
      })
      frame = requestAnimationFrame(syncPosition)
    }
    frame = requestAnimationFrame(syncPosition)
    return () => cancelAnimationFrame(frame)
  }, [tipVisible])

  // Above a control by default, and below a wide one hovered at the pointer (a
  // thread row), as native tooltips sit under the cursor; on the other side
  // when that fits better, and clamped inside the viewport using the
  // unconstrained border-box dimensions. A control marked `right` has it beside it.
  const [place, setPlace] = useState<Place | null>(null)
  useLayoutEffect(() => {
    const node = tipRef.current
    if (!tip || !node) return setPlace(null)
    // Clear any previous maxHeight before measuring so expanding from a short
    // title to multiline text measures the full unconstrained height, then
    // restore it immediately so React won't skip re-applying an unchanged limit.
    const prevMaxHeight = node.style.maxHeight
    node.style.maxHeight = ''
    const box = node.getBoundingClientRect()
    node.style.maxHeight = prevMaxHeight

    const half = box.width / 2
    const sideLeft = (tip.rect.contentRight ?? tip.rect.right) + GAP
    if (tip.side === 'right' && window.innerWidth - sideLeft - MARGIN >= box.width) {
      const room = window.innerHeight - MARGIN * 2
      const centerY = tip.rect.top + tip.rect.height / 2
      const y = Math.max(MARGIN, Math.min(centerY - box.height / 2, window.innerHeight - MARGIN - box.height))
      setPlace({ x: sideLeft + half, y, maxHeight: box.height > room ? room : undefined })
      return
    }

    const atPointer = tip.pointerX !== undefined && tip.rect.width > WIDE_ANCHOR
    const anchorX = atPointer ? tip.pointerX! : tip.rect.left + tip.rect.width / 2
    const x = Math.min(Math.max(anchorX, MARGIN + half), Math.max(MARGIN + half, window.innerWidth - MARGIN - half))

    const usePointerY = tip.pointerY !== undefined && tip.rect.height > TALL_ANCHOR
    const topEdge = usePointerY ? tip.pointerY! - 8 : tip.rect.top
    const bottomEdge = usePointerY ? tip.pointerY! + 18 : tip.rect.bottom
    const height = box.height
    const above = Math.max(0, topEdge - GAP - MARGIN)
    const below = Math.max(0, window.innerHeight - bottomEdge - GAP - MARGIN)

    if (Math.max(above, below) < MIN_ROOM) {
      // The control fills the window (a long calendar event): neither side
      // has room, so overlap its visible top rather than show nothing.
      const room = window.innerHeight - MARGIN * 2
      const y = Math.max(MARGIN, Math.min(Math.max(topEdge, MARGIN) + GAP, window.innerHeight - MARGIN - height))
      setPlace({ x, y, maxHeight: height > room ? room : undefined })
    } else if (atPointer ? height > below && above > below : height <= above || above >= below) {
      const room = Math.min(height, above)
      setPlace({ x, y: topEdge - GAP - room, maxHeight: height > above ? room : undefined })
    } else {
      setPlace({ x, y: bottomEdge + GAP, maxHeight: height > below ? below : undefined })
    }
  }, [tip])

  if (!tip) return null

  return createPortal(
    <span
      role="tooltip"
      ref={tipRef}
      className="pointer-events-none fixed z-[150] w-max -translate-x-1/2 overflow-hidden whitespace-pre-line break-words rounded-lg border border-border bg-chats px-2.5 py-1.5 text-xs font-normal leading-snug text-primary shadow-lg"
      style={{
        left: place?.x ?? 0,
        top: place?.y ?? 0,
        maxWidth: `min(${TIP_MAX_WIDTH}px, calc(100vw - ${MARGIN * 2}px))`,
        maxHeight: place?.maxHeight,
        // Measured unplaced first, then shown where it fits.
        visibility: place ? 'visible' : 'hidden',
      }}
    >
      {tip.text}
    </span>,
    document.body,
  )
}
