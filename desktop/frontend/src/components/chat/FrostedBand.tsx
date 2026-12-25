import type { CSSProperties } from 'react'

// The masks softening the edge that shows in the open. A hard edge holds its
// veil to the last 1rem; a soft one starts fading from halfway.
const FADE_MASK = {
  hard: {
    top: '[mask-image:linear-gradient(to_bottom,transparent,black_1rem)]',
    bottom: '[mask-image:linear-gradient(to_top,transparent,black_1rem)]',
  },
  soft: {
    top: '[mask-image:linear-gradient(to_bottom,transparent,black_50%)]',
    bottom: '[mask-image:linear-gradient(to_top,transparent,black_50%)]',
  },
} as const

// A veil, without blur: blurred text under it reads as a gray smudge.
const EDGE = {
  hard: 'bg-chat/80',
  soft: 'bg-chat/75',
} as const

/** A pill of controls floating over a conversation, drawn like the reader tab's. */
export const GLASS_PILL =
  'glass-pill pointer-events-auto flex items-center gap-0.5 rounded-full border border-border/40 p-1 shadow-float'

/**
 * The scroll edge under floating controls: messages stay visible as movement
 * without their text competing with the controls. A soft edge sits under the
 * glass toolbar, where the pills carry their own frost; a hard one is for
 * where text meets an opaque surface, a pinned header or the composer. A veil,
 * as on Android: under a blur, text that is still half visible smears into
 * ghostly patches. `fade` softens an edge that shows in the
 * open; leave it out when both are covered. Place it with `className`,
 * stopping short of the right edge (`right-3`) to stay off the scrollbar. It
 * takes the pointer, so the slivers under it can't be clicked.
 */
export function FrostedBand({
  edge = 'hard',
  fade,
  className,
  style,
}: {
  edge?: 'soft' | 'hard'
  fade?: 'top' | 'bottom'
  className: string
  style?: CSSProperties
}) {
  return (
    <div
      style={style}
      className={`frosted-band pointer-events-auto absolute ${EDGE[edge]} ${fade ? FADE_MASK[edge][fade] : ''} ${className}`}
    />
  )
}
