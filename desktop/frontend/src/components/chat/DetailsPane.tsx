import { useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { useEscapeKey } from '../../lib/useEscapeKey'
import { PANE_ANIMATION_MS, usePresence } from '../../lib/usePresence'
import { clsx } from '../../lib/utils'

/** From this width of both, in pixels, the pane's 340 leave the conversation
 *  enough to be read in. */
const DOCKED_FROM = 860

/** The pane at the right of a conversation, of mail or a chat, with what there
 *  is to know about it. With enough room it slides open and shut beside the
 *  conversation, and else it lies over it. That goes by the place they share
 *  and not by the window, as a board leaves a conversation only part of it.
 *  Its parent is that place: `relative`, with the two in a row. */
export function DetailsPane({
  open,
  onClose,
  label,
  children,
}: {
  open: boolean
  onClose: () => void
  label?: string
  children: ReactNode
}) {
  const frame = useRef<HTMLDivElement>(null)
  const [docked, setDocked] = useState(false)
  const phase = usePresence(open, PANE_ANIMATION_MS)
  // Not while it slides shut: it is still mounted, but Escape is no longer its to take.
  useEscapeKey(onClose, open)
  useLayoutEffect(() => {
    const place = frame.current?.parentElement
    if (!open || !place) return
    const measure = () => setDocked(place.clientWidth >= DOCKED_FROM)
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(place)
    return () => observer.disconnect()
  }, [open])
  // Lying over the conversation, it just goes.
  if (phase === 'closed' || (phase === 'exiting' && !docked)) return null
  return (
    <div
      ref={frame}
      className={
        docked
          ? clsx(
              'flex w-[340px] shrink-0 overflow-hidden',
              phase === 'entering' && 'animate-pane-open',
              phase === 'exiting' && 'animate-pane-close',
            )
          : 'contents'
      }
    >
      {!docked && <div className="absolute inset-0 z-20 animate-fade-in bg-black/40" onClick={onClose} />}
      <aside
        aria-label={label}
        className={clsx(
          'flex w-[340px] shrink-0 flex-col bg-header',
          !docked && 'absolute inset-y-0 right-0 z-30 max-w-[85vw] animate-slide-in-right shadow-2xl',
        )}
      >
        {children}
      </aside>
    </div>
  )
}
