import { useEffect, useRef, useState, type RefObject } from 'react'

/**
 * The source to give a player whose file can move while it plays: what was just
 * sent gets another address once the service confirms it. A new source stops a
 * player and rewinds it, so one that was started keeps the old address. When
 * that fails, as nothing is there any more, it goes on from the new one.
 */
export function useSteadySource(player: RefObject<HTMLMediaElement | null>, src: string, steady: boolean) {
  const [held, setHeld] = useState(src)
  const resume = useRef<{ at: number; playing: boolean } | null>(null)

  const move = () => {
    const element = player.current
    if (element && steady && isStarted(element)) resume.current = { at: element.currentTime, playing: !element.paused }
    setHeld(src)
  }

  useEffect(() => {
    const element = player.current
    if (src !== held && !(element && isStarted(element) && !element.error)) move()
  }, [src, held])

  return {
    src: steady ? held : src,
    onError: () => {
      if (steady && src !== held) move()
    },
    onLoadedMetadata: () => {
      const element = player.current
      const from = resume.current
      resume.current = null
      if (!element || !from) return
      element.currentTime = from.at
      if (from.playing) void element.play().catch(() => {})
      else element.pause()
    },
  }
}

/** Also when it is paused and was taken back to its start. */
const isStarted = (element: HTMLMediaElement) =>
  !element.paused || element.currentTime > 0 || element.played?.length > 0
