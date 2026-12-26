// What the reader does in a mail (clicks, keys, menus, drags), reported to the
// app. Where the browser has to be told at once whether to act too, it is
// decided here.
import { trackDrags } from '../lib/internalDrags'
import {
  chordFromEvent,
  eventChord,
  isArrowKey,
  isTyping,
  setIdleShortcuts,
  setShortcutOverrides,
  shortcutForChord,
  shortcutIsIdle,
  spaceActivatesTarget,
} from '../lib/shortcuts'
import { imageSrc, isRemote, MEDIA_PREFIX } from './media'
import type { FrameOptions, FrameShortcuts, SendToHost } from './protocol'

const EXTERNAL_PROTOCOLS = new Set(['http:', 'https:', 'mailto:', 'tel:'])
// Image-map `<area>`s navigate like `<a>`s.
const LINK_SELECTOR = 'a[href], area[href]'
const SCROLL_KEYS = ['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown', 'Home', 'End', ' ']

type FrameLink = HTMLAnchorElement | HTMLAreaElement

function linkOf(target: EventTarget | null): FrameLink | null {
  return ((target as Element | null)?.closest?.(LINK_SELECTOR) as FrameLink | null) ?? null
}

function linkUrl(link: FrameLink | null): string | null {
  const rawHref = link?.getAttribute('href') ?? ''
  try {
    // Without a base: a relative link would be one into the app.
    const url = new URL(rawHref)
    return EXTERNAL_PROTOCOLS.has(url.protocol) ? url.href : null
  } catch {
    return null
  }
}

/** Whether a picture is remote and its message may not load it. */
const isBlocked = (src: string, options: FrameOptions) => isRemote(src) && !options.allowRemoteImages

/** The pictures a click on `clicked` opens the gallery with. */
function galleryImages(doc: Document, clicked: HTMLImageElement, options: FrameOptions) {
  const shown = Array.from(doc.querySelectorAll('img')).filter((image) => {
    const src = imageSrc(image)
    if (!src || isBlocked(src, options)) return false
    const width = image.getAttribute('width') || ''
    const height = image.getAttribute('height') || ''
    if ((width === '1' || width === '0') && (height === '1' || height === '0')) return false
    return image.naturalWidth !== 1 && image.naturalHeight !== 1
  })
  return {
    images: shown.map((image) => ({ src: imageSrc(image), filename: image.alt || image.title || 'image' })),
    index: Math.max(0, shown.indexOf(clicked)),
  }
}

export interface FrameEvents {
  setOptions: (options: FrameOptions) => void
  setShortcuts: (shortcuts: FrameShortcuts) => void
}

/** Listens to `doc` for as long as it lives. */
export function reportEvents(doc: Document, send: SendToHost, options: FrameOptions): FrameEvents {
  // A link or image dragged out of the message is not a file drop; a file
  // dragged in over it is one for the pane around this frame.
  trackDrags(doc, {
    onState: (state) => send({ type: 'drag', state }),
    onFiles: (data) =>
      send({
        type: 'fileDrag',
        types: Array.from(data.types ?? []),
        fileTypes: Array.from(data.items ?? [])
          .filter((item) => item.kind === 'file')
          .map((item) => item.type),
      }),
  })

  const scrollIntent = () => send({ type: 'scrollIntent' })
  doc.addEventListener('wheel', scrollIntent, { passive: true })
  doc.addEventListener('touchmove', scrollIntent, { passive: true })

  const onClick = (event: MouseEvent) => {
    if (event.button === 2) return
    const link = linkOf(event.target)
    // A message never navigates its frame, whatever the link: external ones
    // open in the browser instead. Only an in-page `#fragment` is followed.
    if (link && !(link.getAttribute('href') ?? '').trim().startsWith('#')) event.preventDefault()
    const image = (event.target as Element | null)?.closest?.('img') as HTMLImageElement | null
    const src = image ? imageSrc(image) : ''
    // A blocked picture has nothing to show: its link, if any, is followed.
    if (image && src && !isBlocked(src, options)) {
      event.preventDefault()
      event.stopPropagation()
      send({ type: 'images', ...galleryImages(doc, image, options) })
      return
    }
    const url = linkUrl(link)
    if (!url) return
    event.preventDefault()
    event.stopPropagation()
    send({ type: 'open', url })
  }
  doc.addEventListener('click', onClick, true)
  doc.addEventListener('auxclick', onClick, true)

  const onLinkEnter = (event: Event) => send({ type: 'linkHover', url: linkUrl(linkOf(event.target)) })
  const onLinkLeave = (event: MouseEvent | FocusEvent) => {
    const link = linkOf(event.target)
    if (!link || (event.relatedTarget && link.contains(event.relatedTarget as Node))) return
    send({ type: 'linkHover', url: null })
  }
  doc.addEventListener('mouseover', onLinkEnter, true)
  doc.addEventListener('mouseout', onLinkLeave, true)
  doc.addEventListener('focusin', onLinkEnter, true)
  doc.addEventListener('focusout', onLinkLeave, true)

  doc.addEventListener('contextmenu', (event) => {
    if (!options.contextMenu) return
    const at = { type: 'contextMenu', x: event.clientX, y: event.clientY } as const
    const link = linkUrl(linkOf(event.target)) ?? undefined
    // Over selected text the native menu stays, unless the app has one for it
    // (the message menu's Copy / Quote in Reply). The link goes along: on macOS
    // the right-click itself selects a link's text.
    const selection = doc.getSelection()?.toString() ?? ''
    if (selection.trim()) {
      if (!options.selectionMenu) return
      event.preventDefault()
      send({ ...at, link, selection })
      return
    }
    const image = (event.target as Element | null)?.closest?.('img') as HTMLImageElement | null
    const src = image ? imageSrc(image) : ''
    const blocked = isBlocked(src, options)
    const usable = !blocked && (src.startsWith(MEDIA_PREFIX) || isRemote(src))
    if (options.contextMenu === 'except-images' && image && !usable && !blocked) return
    event.preventDefault()
    send({ ...at, link, ...(usable ? { image: src } : {}) })
  })

  // A press inside the message never reaches the app's window, so menus and
  // popovers that close on an outside press would stay open over it.
  doc.addEventListener(
    'pointerdown',
    (event) =>
      send({
        type: 'press',
        x: event.clientX,
        y: event.clientY,
        button: event.button,
        buttons: event.buttons,
        pointerType: event.pointerType ?? '',
      }),
    true,
  )

  doc.addEventListener('keydown', (event) => {
    if (SCROLL_KEYS.includes(event.key)) scrollIntent()
    // The keys the app can act on: ⌘/Ctrl (or Alt) shortcuts such as
    // ⌘/Ctrl+F, bare Up/Down to scroll the message, Esc to go back to the
    // thread list, and the single-key shortcuts (H, R, …), so they keep working
    // after a click into the message.
    const isBareEscape = event.key === 'Escape' && !event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey
    // Esc can't be bound, so chordFromEvent has no chord for it.
    const chord = isBareEscape ? { key: 'Escape' } : chordFromEvent(event) && eventChord(event)
    if (!chord) return
    const isBare = !chord.mod && !chord.alt
    const isBareArrow = isBare && !chord.shift && (chord.key === 'ArrowDown' || chord.key === 'ArrowUp')
    const shortcut = shortcutForChord(chord)
    if (isBare && !isBareArrow && !isBareEscape && !shortcut) return
    // Only the unmodified keys must stand down for a field inside the message
    // (they type, or move the caret), and arrow chords, which move the caret by
    // word or paragraph; ⌘/Ctrl chords still belong to the app.
    if ((isBare || isArrowKey(chord.key)) && isTyping(event.target)) return
    // A control in the message keeps Space for itself.
    if (spaceActivatesTarget(event.key, event.target)) return
    const taken = shortcut ? !shortcutIsIdle(shortcut) : isBareEscape || (isBareArrow && !shortcutIsIdle('arrows'))
    if (taken) event.preventDefault()
    send({ type: 'key', chord, repeat: event.repeat })
  })

  return {
    setOptions(next) {
      options = next
    },
    setShortcuts({ overrides, idle }) {
      setShortcutOverrides(overrides)
      setIdleShortcuts(idle)
    },
  }
}
