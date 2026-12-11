import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'

/** How long the pointer rests on a control before its tip shows. */
const SHOW_DELAY_MS = 150
const TIP_MAX_WIDTH = 280
/** Where a control's `title` waits while its tip is up, so the native one stays away. */
const HELD = 'data-hover-tip'
/** Names the ARIA attribute put in to stand for a held `title`, to take it out again. */
const STANDS_IN = 'data-hover-tip-aria'
/** Gap between the control and its tip, and the least room kept from the window's edge. */
const GAP = 6
const MARGIN = 8

/** The text, and the control's edges it is placed against. */
type Tip = { text: string; x: number; top: number; bottom: number }
/** Where the tip fits: its top edge, and the height it may take. */
type Place = { y: number; maxHeight: number }

/**
 * Shows the `title` of any control inside after a short hover, in place of
 * the native tooltip: WebKit waits about a second before showing that one,
 * and a page can't shorten the wait. While the pointer is on a control its
 * `title` is held in a data attribute (the native tooltip needs it there) and
 * put back when the pointer leaves. Styled after the native tooltip, so
 * controls with fast tips don't look different from those without them.
 *
 * Disabled buttons fire no mouse events in some engines; those keep their
 * native tooltip.
 */
export function HoverTips({ children, className }: { children: ReactNode; className?: string }) {
  const [tip, setTip] = useState<Tip | null>(null)
  const current = useRef<HTMLElement | null>(null)
  const [active, setActive] = useState<HTMLElement | null>(null)
  const container = useRef<HTMLDivElement>(null)
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)

  const hold = (el: HTMLElement) => {
    const title = el.getAttribute('title')
    if (title === null) return
    const previous = el.getAttribute(HELD)
    el.setAttribute(HELD, title)
    el.removeAttribute('title')
    // A title names an icon-only control, and describes one with a name (its
    // text or label): keep that for screen readers while the title is held.
    let standIn = el.getAttribute(STANDS_IN)
    if (standIn && el.getAttribute(standIn) !== previous) {
      // React set that attribute itself meanwhile: it is React's now, to keep.
      el.removeAttribute(STANDS_IN)
      return
    }
    if (!standIn) {
      const named = el.hasAttribute('aria-label') || el.hasAttribute('aria-labelledby') || !!el.textContent?.trim()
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
    if (held !== null && !el.hasAttribute('title')) el.setAttribute('title', held)
    const standIn = el.getAttribute(STANDS_IN)
    if (standIn) {
      el.removeAttribute(standIn)
      el.removeAttribute(STANDS_IN)
    }
  }
  const hide = () => {
    clearTimeout(timer.current)
    setTip(null)
  }
  const leave = () => {
    hide()
    if (current.current) release(current.current)
    current.current = null
    setActive(null)
  }
  const show = (el: HTMLElement, delay: number) => {
    clearTimeout(timer.current)
    timer.current = setTimeout(() => {
      const text = el.getAttribute(HELD)
      if (!text || !el.isConnected) return
      const rect = el.getBoundingClientRect()
      // Centered over the control, but kept inside the window.
      const edge = TIP_MAX_WIDTH / 2 + 8
      const x = Math.min(Math.max(rect.left + rect.width / 2, edge), window.innerWidth - edge)
      setTip({ text, x, top: rect.top, bottom: rect.bottom })
    }, delay)
  }
  const enter = (target: EventTarget | null, container: HTMLElement, delay: number) => {
    const el = target instanceof Element ? target.closest<HTMLElement>(`[title], [${HELD}]`) : null
    const inside = el && container.contains(el) ? el : null
    if (inside === current.current) {
      if (inside) hold(inside)
      return
    }
    leave()
    if (!inside) return
    current.current = inside
    setActive(inside)
    hold(inside)
    show(inside, delay)
  }

  // A title can change under a resting pointer (Saving becomes Saved), and
  // React writes it back when it does: hold it again, and show the new text.
  // A control that goes away takes its tip with it.
  useEffect(() => {
    const root = container.current
    if (!active || !root) return
    const observer = new MutationObserver(() => {
      if (!active.isConnected) {
        if (current.current === active) leave()
        return
      }
      if (!active.hasAttribute('title')) return
      hold(active)
      const text = active.getAttribute(HELD) ?? ''
      setTip((tip) => (tip ? (text ? { ...tip, text } : null) : tip))
    })
    observer.observe(root, { subtree: true, childList: true, attributes: true, attributeFilter: ['title'] })
    return () => observer.disconnect()
    // hold and leave only touch refs and state setters.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active])

  // Above the control, as a menu opens from the footer; below when it won't
  // fit there, and cut to the room there is when it fits neither way.
  const tipRef = useRef<HTMLSpanElement>(null)
  const [place, setPlace] = useState<Place | null>(null)
  useLayoutEffect(() => {
    if (!tip || !tipRef.current) return setPlace(null)
    const height = tipRef.current.scrollHeight
    const above = tip.top - GAP - MARGIN
    const below = window.innerHeight - tip.bottom - GAP - MARGIN
    if (height <= above || above >= below) {
      const room = Math.min(height, above)
      setPlace({ y: tip.top - GAP - room, maxHeight: room })
    } else {
      setPlace({ y: tip.bottom + GAP, maxHeight: below })
    }
  }, [tip])

  // Placed from where the control was: a resize or scroll moves it away.
  useEffect(() => {
    if (!tip) return
    window.addEventListener('resize', hide)
    window.addEventListener('scroll', hide, true)
    return () => {
      window.removeEventListener('resize', hide)
      window.removeEventListener('scroll', hide, true)
    }
    // hide only touches a ref and a state setter.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tip])

  useEffect(
    () => () => {
      clearTimeout(timer.current)
      if (current.current) release(current.current)
    },
    [],
  )

  return (
    <div
      ref={container}
      className={className}
      onMouseOver={(e) => enter(e.target, e.currentTarget, SHOW_DELAY_MS)}
      onMouseMove={() => current.current && hold(current.current)}
      onMouseLeave={leave}
      // Leaving the control itself, not only the footer: the pointer can go
      // straight onto a disabled button, which some engines give no mouseover.
      onMouseOut={(e) => {
        const to = e.relatedTarget
        if (current.current && !(to instanceof Node && current.current.contains(to))) leave()
      }}
      onMouseDown={hide}
      // Enter or Space activates a control with a click and no mousedown: a
      // menu it opens upward must not sit under the tip.
      onClick={hide}
      onKeyDown={(e) => {
        if (e.key === 'Escape') hide()
      }}
      onFocus={(e) => {
        // Keyboard focus only: a click focuses too, and the tip would cover
        // the menu it opens.
        if (e.target instanceof Element && e.target.matches(':focus-visible')) enter(e.target, e.currentTarget, 0)
      }}
      onBlur={leave}
    >
      {children}
      {tip &&
        createPortal(
          <span
            role="tooltip"
            ref={tipRef}
            className="pointer-events-none fixed z-[60] w-max -translate-x-1/2 overflow-hidden whitespace-pre-line break-words rounded-md bg-neutral-800/95 px-2 py-1 text-xs leading-snug text-white shadow-md"
            style={{
              left: tip.x,
              top: place?.y ?? 0,
              maxWidth: TIP_MAX_WIDTH,
              maxHeight: place?.maxHeight,
              // Measured unplaced first, then shown where it fits.
              visibility: place ? 'visible' : 'hidden',
            }}
          >
            {tip.text}
          </span>,
          document.body,
        )}
    </div>
  )
}
