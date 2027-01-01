import { useEffect, useRef, useState, type RefObject } from 'react'
import { isLinuxPlatform } from '../../lib/platform'

/** Larger files aren't read into memory to play them. */
const LARGEST_READ = 256 * 1024 * 1024

/**
 * Reads the app's own file once the player can't load its address, and gives it
 * to the player as a blob: WebKitGTK before 2.54.5 plays nothing from `wails://`,
 * and Flatpak's GNOME runtime can have an older one.
 */
function useReadSource(src: string) {
  const [read, setRead] = useState<{ src: string; url: string } | null>(null)
  const reading = useRef<AbortController | null>(null)

  useEffect(
    () => () => {
      reading.current?.abort()
      reading.current = null
      setRead(null)
    },
    [src],
  )
  useEffect(() => () => void (read && URL.revokeObjectURL(read.url)), [read])

  const readInstead = async () => {
    if (!mayNotPlayFiles() || !src.startsWith('/media/') || reading.current) return
    // Kept once it is read, too: a file that doesn't play then never will.
    const stop = (reading.current = new AbortController())
    try {
      const response = await fetch(src, { signal: stop.signal })
      if (!response.ok || !response.body) return stop.abort()
      const reader = response.body.getReader()
      const parts: Uint8Array<ArrayBuffer>[] = []
      let size = 0
      for (let part = await reader.read(); !part.done; part = await reader.read()) {
        size += part.value.length
        if (size > LARGEST_READ) return stop.abort()
        parts.push(part.value)
      }
      if (stop.signal.aborted) return
      const type = response.headers.get('Content-Type') ?? ''
      setRead({ src, url: URL.createObjectURL(new Blob(parts, { type })) })
    } catch {
      // The player shows that it can't play.
    }
  }
  return { url: read?.src === src ? read.url : src, readInstead }
}

/** Whether this is the desktop app on WebKitGTK. */
export const mayNotPlayFiles = () => window.location.protocol === 'wails:' && isLinuxPlatform(navigator.userAgent)

/**
 * The source to give a player whose file can move while it plays: what was just
 * sent gets another address once the service confirms it. A new source stops a
 * player and rewinds it, so one that was started keeps the old address. When
 * that fails, as nothing is there any more, it goes on from the new one.
 */
export function useSteadySource(player: RefObject<HTMLMediaElement | null>, src: string, steady: boolean) {
  const [held, setHeld] = useState(src)
  const { url, readInstead } = useReadSource(steady ? held : src)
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
    src: url,
    onError: () => {
      if (steady && src !== held) move()
      else void readInstead()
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
