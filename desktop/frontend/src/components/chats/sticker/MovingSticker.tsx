import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react'
import type { ChatMedia } from '../../../generated/protocol'
import { clearMediaSession } from '../../../lib/mediaSession'
import { mayNotPlayFiles, useSteadySource } from '../../chat/useSteadySource'
import type { FromSticker, ToSticker } from './worker'

/** More than any picture takes to draw, on a slow computer too. */
const LONGEST_MS = 10_000

/** How a sticker moves, if it does. Telegram has both kinds. */
export function movingKind({ kind, mime }: ChatMedia): 'drawing' | 'video' | null {
  if (kind !== 'sticker') return null
  // The second is what bridges to Matrix call them.
  if (mime === 'application/x-tgsticker' || mime === 'video/lottie+json') return 'drawing'
  return mime === 'video/webm' || mime === 'video/mp4' ? 'video' : null
}

/** Whether the desktop was asked for less motion: then a click starts them. */
export const prefersStill = () => window.matchMedia?.('(prefers-reduced-motion: reduce)').matches ?? false

/** Whether `place` can be seen: nothing moves for nobody. */
function useInView(place: RefObject<HTMLElement | null>): boolean {
  const [near, setNear] = useState(() => typeof IntersectionObserver === 'undefined')
  const [hidden, setHidden] = useState(() => document.hidden)
  useEffect(() => {
    const changed = () => setHidden(document.hidden)
    document.addEventListener('visibilitychange', changed)
    return () => document.removeEventListener('visibilitychange', changed)
  }, [])
  useEffect(() => {
    if (!place.current || typeof IntersectionObserver === 'undefined') return
    const observer = new IntersectionObserver((entries) => setNear(entries[entries.length - 1].isIntersecting), {
      rootMargin: '100px',
    })
    observer.observe(place.current)
    return () => observer.disconnect()
  }, [place])
  return near && !hidden
}

type Props = {
  src: string
  /** How large it is shown. */
  width: number
  height: number
  still: boolean
  /** It can't be shown here. */
  onFail: () => void
}

export function MovingSticker({ how, ...props }: Props & { how: 'drawing' | 'video' }) {
  return how === 'video' ? <VideoSticker {...props} /> : <DrawnSticker {...props} />
}

function DrawnSticker({ src, width, height, still, onFail }: Props) {
  const place = useRef<HTMLSpanElement>(null)
  const inView = useInView(place)
  // From when it is first seen: many in a chat never are.
  const [seen, setSeen] = useState(false)
  if (inView && !seen) setSeen(true)
  const moves = inView && !still
  const now = useRef({ moves, onFail })
  now.current = { moves, onFail }
  const tell = useRef<((moves: boolean) => void) | null>(null)

  useEffect(() => {
    if (!seen || !place.current) return
    const stop = new AbortController()
    let worker: Worker | undefined
    let late: ReturnType<typeof setTimeout> | undefined
    const end = () => {
      stop.abort()
      clearTimeout(late)
      worker?.terminate()
      tell.current = null
    }
    const fail = () => {
      if (stop.signal.aborted) return
      end()
      now.current.onFail()
    }
    const expect = () => {
      clearTimeout(late)
      late = setTimeout(fail, LONGEST_MS)
    }
    // Made here, as a canvas can be handed to one worker only.
    const canvas = document.createElement('canvas')
    const scale = Math.min(window.devicePixelRatio || 1, 3)
    canvas.width = Math.round(width * scale)
    canvas.height = Math.round(height * scale)
    canvas.className = 'block h-full w-full'
    place.current.replaceChildren(canvas)
    const start = async () => {
      // Within the script, to be started from a blob: WebKitGTK starts no
      // worker from `wails://`.
      const { default: StickerWorker } = await import('./worker?worker&inline')
      const response = await fetch(src, { signal: stop.signal })
      if (!response.ok) throw new Error(`no sticker: ${response.status}`)
      const file = await response.blob()
      if (stop.signal.aborted) return
      const drawer = new StickerWorker()
      worker = drawer
      drawer.onerror = fail
      drawer.onmessage = ({ data }: MessageEvent<FromSticker>) => {
        if (data === 'failed') return fail()
        if (now.current.moves) expect()
        else clearTimeout(late)
      }
      const offscreen = canvas.transferControlToOffscreen()
      const first: ToSticker = { canvas: offscreen, file, moves: now.current.moves }
      drawer.postMessage(first, [offscreen])
      expect()
      tell.current = (moves) => {
        drawer.postMessage({ moves } satisfies ToSticker)
        if (moves) expect()
      }
    }
    start().catch(fail)
    return end
  }, [seen, src, width, height])

  useEffect(() => tell.current?.(moves), [moves])

  return <span ref={place} className="block h-full w-full" />
}

function VideoSticker({ src, still, onFail }: Props) {
  const player = useRef<HTMLVideoElement>(null)
  const inView = useInView(player)
  const moves = inView && !still
  const source = useSteadySource(player, src, true)

  useEffect(() => {
    if (moves) void player.current?.play()?.catch(() => {})
    else player.current?.pause()
  }, [moves, source.src])

  // WebKitGTK keeps playing what is only taken off the page (VideoAttachment).
  useLayoutEffect(() => {
    const element = player.current
    return () => {
      if (!element) return
      element.pause()
      element.removeAttribute('src')
      element.load()
      clearMediaSession()
    }
  }, [])

  return (
    <video
      ref={player}
      {...source}
      onError={() => {
        // Its address may fail where the file itself, read first, plays.
        if (source.src.startsWith('blob:') || !mayNotPlayFiles()) onFail()
        else source.onError()
      }}
      muted
      loop
      playsInline
      preload="auto"
      draggable={false}
      className="block h-full w-full object-contain"
    />
  )
}
