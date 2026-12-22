import { useConversationView } from './conversationView'
import type { Attachment } from '../../types'
import { useValue } from '@legendapp/state/react'
import { useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from '../../lib/i18n'
import type { BubbleView, FrameImage } from '../../mailFrame/protocol'
import { Gallery, type GalleryItem } from './Gallery'
import { HtmlFrame, type FrameReport, type HtmlFrameHandle } from './HtmlFrame'
import { prepareBubbleHtml } from './bubbleHtml'
import { bodyContentKey, mediaKeyFromSrc } from './messageHelpers'
import { useMessageFrameFont } from './useMessageFrameFont'
import { markOwnSignature } from './ownSignatureMark'
import { isQuoteUnfolded, setQuoteUnfolded } from './quoteFold'
import { BodyFoldContext } from './longBodyFold'
import { useBubbleTheme } from './useFrameTheme'
import type { FrameSurface } from './frameTheme'
import { settings$ } from '../../states/settings'

const DEFAULT_FRAME_HEIGHT = 120
const HEIGHT_CHANGE_EPSILON = 1
const FRAME_OVERSCAN = '150% 0px'
const measuredHeights = new Map<string, number>()
// What each document last reported to onNaturalWidth, so a remounted bubble takes
// its width before it first paints instead of flashing at full width.
const naturalWidths = new Map<string, number | null>()
// Renders an email's HTML body in a self-sizing isolated iframe. The script in
// the frame (mailFrame/bubble.ts) themes and measures the document; this grows
// the frame to fit while the bubble wrapper owns scrolling.
export function BubbleHtmlFrame({
  html,
  attachments,
  outgoing = false,
  surface = 'bubble',
  allowRemote = false,
  article = false,
  mediaMissing = 0,
  searchQuery = '',
  activeSearchOffset = -1,
  onLinkHover,
  onUserScrollIntent,
  onNaturalWidth,
  ownSignature: accountSignature = '',
}: {
  html: string
  attachments?: Attachment[]
  /** Which bubble the frame sits in: its colors are the ones the frame paints with. */
  outgoing?: boolean
  /** A chat bubble, a draft's, or a traditional layout's row: what a darkened body blends onto. */
  surface?: FrameSurface
  /** Loosen the baked CSP so this message's remote content loads. */
  allowRemote?: boolean
  article?: boolean
  /** How many attachment files this message refers to are not on disk yet. */
  mediaMissing?: number
  /** In-thread search query; matches are marked inside the frame document. */
  searchQuery?: string
  /** Which of this frame's matches the search is parked on, -1 for none. */
  activeSearchOffset?: number
  onLinkHover?: (url: string | null) => void
  onUserScrollIntent?: () => void
  /** Reports the width a text-only document needs, or null for one that should fill the bubble. */
  onNaturalWidth?: (width: number | null) => void
  /** My signature as plain text, when this is a message I sent: it folds with the quote. */
  ownSignature?: string
}) {
  const { active } = useConversationView()
  const activeRef = useRef(active)
  activeRef.current = active
  const { t } = useTranslation()
  const messageFont = useMessageFrameFont()
  const bubbleTheme = useBubbleTheme(outgoing, surface)
  const autoFit = useValue(settings$.autoFitMessages)
  const onNaturalWidthRef = useRef(onNaturalWidth)
  onNaturalWidthRef.current = onNaturalWidth
  // My signature of today may not be the one in an older message, and is then
  // none of its frame's business: only a message that has it is given it.
  const ownSignature = useMemo(
    () =>
      accountSignature && markOwnSignature(new DOMParser().parseFromString(html, 'text/html'), accountSignature)
        ? accountSignature
        : '',
    [html, accountSignature],
  )
  // Everything the frame's document is built from. Typography is part of it:
  // the same HTML measures to a different height once the message font or text
  // size changes, and so is remote content, since revealing it usually makes the
  // document taller, and fitting wide tables, which makes it shorter. A change
  // here reloads the frame.
  const documentKey = useMemo(
    () =>
      `${messageFont.family ?? ''}:${messageFont.zoom}:${allowRemote}:${article}:${autoFit}:${bodyContentKey(ownSignature)}:${bodyContentKey(html)}`,
    [html, messageFont, allowRemote, article, autoFit, ownSignature],
  )
  // Re-preparing the document is what re-renders the frame with new typography.
  // The theme isn't baked in: its decision needs the rendered document, so it is
  // applied to the live document instead (see applyBubbleTheme).
  const prepareHtml = useCallback(
    (raw: string) => prepareBubbleHtml(raw, messageFont, allowRemote),
    // By what is in the font: an equal one must not replace the document, which
    // documentKey would then not tell.
    [messageFont.family, messageFont.zoom, allowRemote],
  )
  // The appearance changes the height too — a self-styled message gets a padded
  // card in a dark theme — but repaints the live document instead of reloading
  // it, so it is the one dimension a measurement reads live.
  const appearanceRef = useRef(bubbleTheme.appearance)
  appearanceRef.current = bubbleTheme.appearance
  const cacheKey = `${documentKey}:${bubbleTheme.appearance}`
  const cachedHeight = measuredHeights.get(cacheKey)
  const [height, setHeight] = useState(() => cachedHeight ?? DEFAULT_FRAME_HEIGHT)
  const [nearViewport, setNearViewport] = useState(() => active && typeof IntersectionObserver === 'undefined')
  const hostRef = useRef<HTMLDivElement | null>(null)
  const heightRef = useRef(height)
  // Whether the document in the frame has been themed and measured. Until then
  // the frame is hidden, so the message is never seen in its unthemed colors
  // at the placeholder height. That happens as soon as the document is parsed,
  // not at `load`, which waits for every picture.
  // A height remembered from an earlier mount sizes the frame but does not
  // show it: the document in it is a new one, and has not been themed.
  const [measured, setMeasured] = useState(false)
  // The document the frame was last themed and measured for, so a new one
  // starts over and one that reported before the effect below is left alone.
  const heightKeyRef = useRef<string | null>(null)
  const frameRef = useRef<HtmlFrameHandle | null>(null)
  // The document that is themed, null until one is: what the effects below
  // send to the frame has a document to act on.
  const [readyKey, setReadyKey] = useState<string | null>(null)
  const shownThemeRef = useRef(bubbleTheme)
  const [galleryItems, setGalleryItems] = useState<GalleryItem[]>([])
  const [galleryIndex, setGalleryIndex] = useState<number | null>(null)
  const quoteKey = useMemo(() => bodyContentKey(html), [html])
  // Opening the quote unfolds the body around the frame, and that body's
  // "Show less" closes it again (see BodyFoldContext).
  const bodyFold = useContext(BodyFoldContext)
  const bodyFoldRef = useRef(bodyFold)
  bodyFoldRef.current = bodyFold
  useLayoutEffect(() => {
    bodyFold.setQuoteCloser(() => frameRef.current?.post({ type: 'foldQuote', open: false }))
    return () => bodyFold.setQuoteCloser(null)
  }, [bodyFold])

  const openImage = useCallback(
    (images: FrameImage[], index: number) => {
      setGalleryItems(
        images.map((image) => ({
          ...image,
          mime: attachments?.find((att) => att.key === mediaKeyFromSrc(image.src))?.mime,
        })),
      )
      setGalleryIndex(index)
    },
    [attachments],
  )

  // A document measured before sizes its bubble before the first paint; the frame
  // only loads after that, so waiting for its measurement would show the bubble
  // at full width first.
  useLayoutEffect(() => {
    if (naturalWidths.has(documentKey)) onNaturalWidthRef.current?.(naturalWidths.get(documentKey) ?? null)
  }, [documentKey])

  // Only a new document starts over: hidden, at the height it measured to last
  // time or else the placeholder. A theme change keeps the height it has — the
  // frame is still showing a measured document — and the resize observer files
  // the new one if the canvas changes its box. The frame can report
  // before this effect; undoing its work would hide
  // the message it has just themed.
  useEffect(() => {
    if (heightKeyRef.current === documentKey) return
    const nextHeight = measuredHeights.get(`${documentKey}:${appearanceRef.current}`) ?? DEFAULT_FRAME_HEIGHT
    heightRef.current = nextHeight
    setHeight(nextHeight)
    setMeasured(false)
  }, [documentKey])

  useEffect(() => {
    const host = hostRef.current
    if (!host || typeof IntersectionObserver === 'undefined') {
      if (active) setNearViewport(true)
      return
    }

    const scrollRoot = host.closest('.message-scroll')
    const observer = new IntersectionObserver(
      ([entry]) => {
        const near = entry?.isIntersecting ?? false
        // Hidden tabs keep their geometry and existing frames. Ignore callbacks
        // there, but keep virtualizing bodies scrolled away in the active view.
        if (!activeRef.current) return
        if (!near) {
          setMeasured(false)
          setReadyKey(null)
        }
        setNearViewport(near)
      },
      {
        root: scrollRoot,
        rootMargin: FRAME_OVERSCAN,
      },
    )
    observer.observe(host)
    return () => observer.disconnect()
  }, [documentKey, active])

  useEffect(() => {
    if (!active) setGalleryIndex(null)
  }, [active])

  const frameView = (): BubbleView => {
    shownThemeRef.current = bubbleTheme
    return {
      kind: 'bubble',
      article,
      autoFit,
      theme: bubbleTheme,
      ownSignature,
      quoteOpen: isQuoteUnfolded(quoteKey),
      labels: {
        quote: { show: t('chat.showQuotedText'), hide: t('chat.hideQuotedText') },
        signature: { show: t('chat.showSignature'), hide: t('chat.hideSignature') },
        copyCode: t('chat.copyCode'),
      },
    }
  }

  // Scrolls whatever is around the frame, which is sized to its content and
  // has nothing to scroll itself, to a part of its document.
  const scrollToSpan = (top: number, bottom: number, options: ScrollIntoViewOptions) => {
    const host = hostRef.current
    if (!host) return
    const spot = document.createElement('div')
    spot.style.cssText = `position:absolute;left:0;width:1px;top:${top}px;height:${Math.max(1, bottom - top)}px;visibility:hidden`
    host.append(spot)
    spot.scrollIntoView(options)
    spot.remove()
  }

  // Reports are of the current document only (HtmlFrame drops others).
  const handleReport = (report: FrameReport, frame: HTMLIFrameElement) => {
    switch (report.type) {
      case 'ready':
        setReadyKey(documentKey)
        // A remount is already at the height this document measured to: show it
        // the moment it is themed, and let the measurement that follows correct
        // the height if the layout has changed since.
        if (measuredHeights.has(cacheKey)) {
          heightKeyRef.current = documentKey
          setMeasured(true)
        }
        break
      case 'height':
        // Filed under this document, in whatever appearance is painting it now.
        measuredHeights.set(`${documentKey}:${appearanceRef.current}`, report.height)
        heightKeyRef.current = documentKey
        setMeasured(true)
        if (Math.abs(report.height - heightRef.current) < HEIGHT_CHANGE_EPSILON) return
        heightRef.current = report.height
        setHeight(report.height)
        break
      case 'naturalWidth':
        naturalWidths.set(documentKey, report.width)
        onNaturalWidthRef.current?.(report.width)
        break
      case 'quote':
        setQuoteUnfolded(quoteKey, !!report.open)
        if (report.open && report.byReader) bodyFoldRef.current.quoteOpened()
        break
      case 'focus':
        bodyFoldRef.current.focused(frame.getBoundingClientRect().top + report.bottom, () =>
          scrollToSpan(report.top, report.bottom, { block: 'nearest' }),
        )
        break
      case 'reveal':
        // Moves the conversation container, which is how stepping between two
        // hits inside one long message goes anywhere. Once the frame has the
        // height reported just before: unfolding the quote made room for it.
        if (!activeRef.current) break
        onUserScrollIntent?.()
        requestAnimationFrame(() => scrollToSpan(report.top, report.bottom, { block: 'center', behavior: 'smooth' }))
        break
    }
  }

  // Repaint a live frame when the theme changes under it: the document isn't
  // rebuilt for a theme (only typography is baked in), so nothing else would.
  useEffect(() => {
    if (readyKey !== documentKey || shownThemeRef.current === bubbleTheme) return
    shownThemeRef.current = bubbleTheme
    frameRef.current?.post({ type: 'bubbleTheme', theme: bubbleTheme })
  }, [readyKey, documentKey, bubbleTheme])

  // A body can be shown before its attachment files are back on disk. When they
  // arrive the HTML is the same, so the frame keeps its document, and a picture
  // that already failed stays broken unless it is asked for again. Any drop in
  // the count is a file that came back, whether or not the rest followed.
  const mediaMissingRef = useRef(mediaMissing)
  const mediaRestoredRef = useRef(false)
  useEffect(() => {
    if (mediaMissing < mediaMissingRef.current) mediaRestoredRef.current = true
    mediaMissingRef.current = mediaMissing
    if (!mediaRestoredRef.current || readyKey !== documentKey) return
    // Files still being fetched keep this as a retry should they fail.
    mediaRestoredRef.current = false
    frameRef.current?.post({ type: 'retryMedia' })
  }, [mediaMissing, readyKey, documentKey])

  // Mark search hits in the live document: when the query, the active match, or
  // the document itself changes. An empty query clears them.
  const searchedRef = useRef<string | null>(null)
  useEffect(() => {
    if (readyKey !== documentKey) {
      searchedRef.current = null
      return
    }
    if (!searchQuery && !searchedRef.current) return
    searchedRef.current = searchQuery
    frameRef.current?.post({
      type: 'search',
      query: searchQuery,
      active: activeSearchOffset,
      reveal: activeRef.current,
    })
  }, [readyKey, documentKey, searchQuery, activeSearchOffset])

  // Browsers don't lay out a frame of another origin while it is off screen, so
  // one waiting there would keep the height of its old width until it scrolls in.
  useEffect(() => {
    const host = hostRef.current
    if (!host || typeof ResizeObserver === 'undefined') return
    let width = host.clientWidth
    const observer = new ResizeObserver(() => {
      if (host.clientWidth === width) return
      width = host.clientWidth
      frameRef.current?.post({ type: 'measure' })
    })
    observer.observe(host)
    return () => observer.disconnect()
  }, [])

  return (
    <>
      <div ref={hostRef} style={{ height }} className="relative w-full">
        {nearViewport && (
          <HtmlFrame
            // Not part of the document's HTML, but its layout was changed for
            // them: a different one starts from a new document.
            key={`${autoFit}:${bodyContentKey(ownSignature)}`}
            ref={frameRef}
            attachments={attachments}
            allowRemoteImages={allowRemote}
            html={html}
            prepareHtml={prepareHtml}
            title={t('chat.messageHtml')}
            className="block w-full border-0 bg-transparent"
            style={{
              height,
              overflow: 'hidden',
              visibility: active && measured && heightKeyRef.current === documentKey ? 'visible' : 'hidden',
            }}
            scrolling="no"
            view={frameView}
            onReport={handleReport}
            onOpenImage={openImage}
            onLinkHover={onLinkHover}
            onUserScrollIntent={onUserScrollIntent}
            forwardContextMenu
            selectionMenu
          />
        )}
      </div>
      {active && galleryIndex !== null && galleryItems[galleryIndex] && (
        <Gallery
          items={galleryItems}
          index={galleryIndex}
          onIndexChange={setGalleryIndex}
          onClose={() => setGalleryIndex(null)}
        />
      )}
    </>
  )
}
