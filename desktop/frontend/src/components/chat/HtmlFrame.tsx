import { forwardRef, useCallback, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef } from 'react'
import type { CSSProperties, Ref } from 'react'
import { noteDrag } from '../../lib/internalDrags'
import { copyText, openExternal } from '../../lib/native'
import { onShortcutsChanged, shortcutState } from '../../lib/shortcuts'
import { noteFileDragOverFrame } from '../../lib/useFileDrop'
import type { FrameImage, FrameMessage, FrameOptions, FrameView, HostMessage } from '../../mailFrame/protocol'
import { fetchFrameMedia, isOwnMedia, mailFrameDocument } from './mailFrameDocument'
import { imageSource } from './messageHelpers'
import type { Attachment } from '../../types'

const EXTERNAL_PROTOCOLS = new Set(['http:', 'https:', 'mailto:', 'tel:'])
// No message is this tall; a frame that says so isn't telling the truth.
const MAX_FRAME_HEIGHT = 1_000_000
const MAX_GALLERY_IMAGES = 1000

/** What a view hears of its frame, once checked. */
export type FrameReport = Extract<
  FrameMessage,
  { type: 'ready' | 'height' | 'naturalWidth' | 'quote' | 'focus' | 'reveal' }
>

export interface HtmlFrameHandle {
  element: () => HTMLIFrameElement | null
  /** Dropped while the frame's document isn't there yet: `view` has it start
   *  from what is current by then. */
  post: (message: HostMessage) => void
}

interface HtmlFrameProps {
  html: string
  /** The mail's files, which are all the frame is handed when it asks. */
  attachments?: readonly Attachment[]
  title: string
  className?: string
  style?: CSSProperties
  scrolling?: 'auto' | 'yes' | 'no'
  prepareHtml?: (html: string) => string
  /** How the frame is to show the message, asked when its document is there. */
  view: () => FrameView
  onReport?: (report: FrameReport, frame: HTMLIFrameElement) => void
  /** A click on one of the message's pictures. */
  onOpenImage?: (images: FrameImage[], index: number) => void
  onLinkHover?: (url: string | null) => void
  onUserScrollIntent?: () => void
  // When set, right-clicks inside the frame are blocked from showing the
  // browser's native menu and re-dispatched as a `contextmenu` event on the
  // iframe element, so a custom menu registered on a parent element fires
  // instead. Pictures carry `meronImage` for save/copy, plus `meronImageKey`
  // when cached. 'except-images' leaves unsupported sources (e.g. data URLs)
  // native.
  forwardContextMenu?: boolean | 'except-images'
  /** Whether the menu around the frame has something for selected text, which
   *  otherwise keeps the native one. */
  selectionMenu?: boolean
  allowRemoteImages?: boolean
}

const text = (value: unknown): value is string => typeof value === 'string'
const finite = (value: unknown): value is number => typeof value === 'number' && Number.isFinite(value)
const span = (message: { top: unknown; bottom: unknown }) => finite(message.top) && finite(message.bottom)

/** Whether the reader has just clicked or pressed a key. The browser tells the
 *  page also when that was inside a frame, and no script can make it say so:
 *  what only a reader does in a mail isn't done for one that merely says so. */
const readerActed = () => navigator.userActivation?.isActive ?? true

function externalUrl(url: unknown): string | null {
  if (!text(url)) return null
  try {
    return EXTERNAL_PROTOCOLS.has(new URL(url).protocol) ? url : null
  } catch {
    return null
  }
}

// Shows a mail in a frame of an origin of its own, where nothing it does could
// reach the app. The script that works on the mail's document for the app runs
// in there too (mailFrame/), and every message out of the frame is checked
// here as if the mail's sender had written it.
export const HtmlFrame = forwardRef(function HtmlFrame(props: HtmlFrameProps, forwardedRef: Ref<HtmlFrameHandle>) {
  const {
    html,
    title,
    className,
    style,
    scrolling,
    prepareHtml,
    forwardContextMenu,
    selectionMenu,
    allowRemoteImages,
  } = props
  const iframeRef = useRef<HTMLIFrameElement | null>(null)
  const { srcDoc, frameId } = useMemo(
    () => mailFrameDocument(prepareHtml ? prepareHtml(html) : html),
    [html, prepareHtml],
  )
  const options = useMemo<FrameOptions>(
    () => ({
      contextMenu: forwardContextMenu ?? false,
      selectionMenu: selectionMenu ?? false,
      allowRemoteImages: allowRemoteImages ?? false,
    }),
    [forwardContextMenu, selectionMenu, allowRemoteImages],
  )
  const current = useRef({ props, options, frameId })
  current.current = { props, options, frameId }

  const post = useCallback((message: HostMessage) => {
    // The frame's origin is opaque, so there is none to name; the page's own
    // policy keeps the frame from going anywhere else.
    iframeRef.current?.contentWindow?.postMessage({ frame: current.current.frameId, message }, '*')
  }, [])
  useImperativeHandle(forwardedRef, () => ({ element: () => iframeRef.current, post }), [post])

  useLayoutEffect(() => {
    const abort = new AbortController()
    const dispatchOnFrame = (frame: HTMLIFrameElement, event: Event) => frame.dispatchEvent(event)

    const receive = (message: FrameMessage, frame: HTMLIFrameElement) => {
      const { props, options, frameId } = current.current
      const at = (x: number, y: number) => {
        const rect = frame.getBoundingClientRect()
        // Inside the frame, whatever it says.
        return {
          clientX: rect.left + Math.min(Math.max(0, x), rect.width || x),
          clientY: rect.top + Math.min(Math.max(0, y), rect.height || y),
        }
      }
      switch (message.type) {
        case 'parsed':
          post({ type: 'start', view: props.view(), options, shortcuts: shortcutState() })
          return
        case 'media': {
          const { url } = message
          if (!text(url)) return
          void fetchFrameMedia(props.attachments, url, abort.signal).then((blob) => {
            if (!abort.signal.aborted && current.current.frameId === frameId) post({ type: 'media', url, blob })
          })
          return
        }
        case 'ready':
        case 'quote':
          props.onReport?.(message, frame)
          return
        case 'height':
          if (finite(message.height))
            props.onReport?.({ type: 'height', height: Math.min(Math.max(0, message.height), MAX_FRAME_HEIGHT) }, frame)
          return
        case 'naturalWidth':
          if (message.width === null || (finite(message.width) && message.width > 0)) props.onReport?.(message, frame)
          return
        case 'focus':
        case 'reveal':
          if (span(message)) props.onReport?.(message, frame)
          return
        case 'images': {
          if (!Array.isArray(message.images) || !readerActed()) return
          const index = finite(message.index) ? Math.max(0, Math.floor(message.index)) : 0
          const from = index - (index % MAX_GALLERY_IMAGES)
          const images = message.images.slice(from, from + MAX_GALLERY_IMAGES).map((image) => ({
            src: text(image?.src) ? image.src : '',
            filename: text(image?.filename) ? image.filename : 'image',
          }))
          const clicked = images[index - from]
          const shown = images.filter(
            ({ src }) =>
              /^data:image\//i.test(src) ||
              isOwnMedia(props.attachments, src) ||
              (options.allowRemoteImages && !!imageSource(src)?.url),
          )
          if (shown.length) props.onOpenImage?.(shown, Math.max(0, shown.indexOf(clicked)))
          return
        }
        case 'copy':
          if (text(message.text) && readerActed()) copyText(message.text).catch(() => undefined)
          return
        case 'open': {
          const url = externalUrl(message.url)
          if (url && readerActed()) openExternal(url)
          return
        }
        case 'linkHover':
          props.onLinkHover?.(externalUrl(message.url))
          return
        case 'scrollIntent':
          props.onUserScrollIntent?.()
          return
        case 'press': {
          if (!finite(message.x) || !finite(message.y)) return
          const init = {
            bubbles: true,
            ...at(message.x, message.y),
            button: Number(message.button) || 0,
            buttons: Number(message.buttons) || 0,
          }
          dispatchOnFrame(
            frame,
            typeof PointerEvent === 'function'
              ? new PointerEvent('pointerdown', { ...init, pointerType: String(message.pointerType) })
              : new MouseEvent('pointerdown', init),
          )
          dispatchOnFrame(frame, new MouseEvent('mousedown', init))
          return
        }
        case 'contextMenu': {
          if (!options.contextMenu || !finite(message.x) || !finite(message.y)) return
          const event = new MouseEvent('contextmenu', {
            bubbles: true,
            cancelable: true,
            ...at(message.x, message.y),
          })
          const link = externalUrl(message.link)
          const source = text(message.image) ? imageSource(message.image) : null
          const shown = source?.key ? isOwnMedia(props.attachments, message.image!) : options.allowRemoteImages
          const image = shown ? source : null
          Object.assign(event, {
            ...(link ? { meronLinkUrl: link } : {}),
            ...(text(message.selection) ? { meronSelection: message.selection } : {}),
            ...(image ? { meronImageKey: image.key, meronImage: image } : {}),
          })
          dispatchOnFrame(frame, event)
          return
        }
        case 'key': {
          const { chord } = message
          // A key pressed in there finds the focus in there. Anything else
          // would be the frame pressing the app's keys for the user.
          if (!text(chord?.key) || document.activeElement !== frame) return
          // Esc alone doesn't count as the reader acting, and does no harm.
          if (chord.key !== 'Escape' && !readerActed()) return
          // Answered in AppHotkeys and the windows of their own, as the page's
          // own keys are. Whether the browser acts too was settled in the frame.
          window.dispatchEvent(
            new CustomEvent('meron.frameKeyDown', {
              cancelable: true,
              detail: {
                key: chord.key,
                ...(chord.mod ? { mod: true } : {}),
                ...(chord.alt ? { alt: true } : {}),
                ...(chord.shift ? { shift: true } : {}),
                repeat: !!message.repeat,
              },
            }),
          )
          return
        }
        case 'drag':
          if (['started', 'ended', 'none'].includes(message.state)) noteDrag(message.state)
          return
        case 'fileDrag':
          if (Array.isArray(message.types) && Array.isArray(message.fileTypes))
            noteFileDragOverFrame(frame, {
              types: message.types.filter(text),
              fileTypes: message.fileTypes.filter(text),
            })
      }
    }

    const onMessage = (event: MessageEvent) => {
      const frame = iframeRef.current
      if (!frame?.contentWindow || event.source !== frame.contentWindow) return
      // One of the document this one replaced.
      if (event.data?.frame !== current.current.frameId || !event.data.message) return
      receive(event.data.message as FrameMessage, frame)
    }
    window.addEventListener('message', onMessage)
    const stopShortcuts = onShortcutsChanged(() => post({ type: 'shortcuts', shortcuts: shortcutState() }))
    // A frame that outlived the listener before this one (StrictMode).
    post({ type: 'hello' })
    return () => {
      abort.abort()
      window.removeEventListener('message', onMessage)
      stopShortcuts()
    }
  }, [post])

  useEffect(() => post({ type: 'options', options }), [post, options])

  return (
    <iframe
      ref={iframeRef}
      srcDoc={srcDoc}
      // Never `allow-same-origin`: with it, whatever ran in here would be the app.
      sandbox="allow-scripts"
      title={title}
      className={className}
      style={style}
      scrolling={scrolling}
    />
  )
})
