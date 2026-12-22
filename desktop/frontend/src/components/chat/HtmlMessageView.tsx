import { type ReactNode, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { Attachment } from '../../types'
import { Gallery, type GalleryItem } from './Gallery'
import { HtmlFrame, type FrameReport, type HtmlFrameHandle } from './HtmlFrame'
import { LinkHoverPreview } from './LinkHoverPreview'
import { mediaKeyFromSrc, mediaSrc, readerAttachmentImages, readerAttachmentVideos } from './messageHelpers'
import { stripTrackingPixels } from './readerHtml'
import { applyRemoteContentPolicy } from './remoteContentCsp'
import { useMessageFrameFont } from './useMessageFrameFont'
import { useReaderTheme } from './useFrameTheme'
import { VideoAttachment } from './VideoAttachment'
import { attachmentDragProps } from '../../lib/attachmentDrag'
import { downloadAttachment } from '../../states/mail'
import { useTranslation } from '../../lib/i18n'
import type { FrameImage, ReaderView } from '../../mailFrame/protocol'
import { MIN_FRAME_HEIGHT } from './frameHeight'

const readerScrollPositions = new Map<string, number>()

interface HtmlMessageViewProps {
  scrollKey: string
  title: string
  /** Iframe-ready HTML, or undefined for a plain-text message. */
  html?: string
  /** Plain-text body, shown in Plain mode or when no HTML is available. */
  text: string
  /** Attachments snapshotted with the reader tab; used for plain/image-only messages. */
  attachments?: Attachment[]
  viewMode: 'html' | 'plain'
  /** Whether this message's remote content may load right now. The body was
   *  baked with the policy in force when the thread was read, so a reveal or a
   *  withdrawn allowance since then has to be applied to its CSP here. */
  allowRemote?: boolean
  /** A feed article rather than mail: keeps the larger reading size. */
  article?: boolean
  /** Whether the menu around the view has something for selected text. */
  selectionMenu?: boolean
  /** Scrolls with the body, above it: the message's subject and addresses. */
  header?: ReactNode
  /** Scrolls with the body, below it: room to clear floating controls. */
  footer?: ReactNode
}

// Renders a single message either as its original email HTML (in an isolated
// iframe, see HtmlFrame) or as the plain-text body. The HTML arrives
// pre-prepared from the backend: `cid:` inline images rewritten to
// `/media/<key>`, oversized images capped to the reader width, and a CSP <meta>
// that gates remote images. The script in the frame (mailFrame/reader.ts)
// styles and measures the document.
export function HtmlMessageView({
  scrollKey,
  title,
  html,
  text,
  attachments,
  viewMode,
  allowRemote = false,
  article = false,
  selectionMenu = false,
  header,
  footer,
}: HtmlMessageViewProps) {
  const { t } = useTranslation()
  const frameRef = useRef<HtmlFrameHandle | null>(null)
  const textRef = useRef<HTMLDivElement | null>(null)
  const contentRef = useRef<HTMLDivElement | null>(null)
  const messageFont = useMessageFrameFont()
  const readerTheme = useReaderTheme()
  const [hoveredLink, setHoveredLink] = useState<string | null>(null)
  const [galleryItems, setGalleryItems] = useState<GalleryItem[]>([])
  const [galleryIndex, setGalleryIndex] = useState<number | null>(null)
  const pendingScrollTop = useRef<number | null>(null)
  const lastRestoredScrollTop = useRef<number | null>(null)
  const positionKey = `${scrollKey}:${viewMode}`
  const attachmentImages = useMemo(
    () => readerAttachmentImages(attachments, viewMode === 'html' ? html : undefined, allowRemote),
    [attachments, html, viewMode, allowRemote],
  )

  const attachmentVideos = useMemo(
    () => readerAttachmentVideos(attachments, viewMode === 'html' ? html : undefined, allowRemote),
    [attachments, html, viewMode, allowRemote],
  )
  const hasAttachments = attachmentImages.length > 0 || attachmentVideos.length > 0
  const [frameHeight, setFrameHeight] = useState(MIN_FRAME_HEIGHT)
  const videoPlayers = attachmentVideos.length > 0 && (
    <div className="flex flex-col gap-2">
      {attachmentVideos.map((video, index) => (
        <VideoAttachment
          key={`${scrollKey}-${index}`}
          src={mediaSrc(video)}
          attachment={video}
          onSave={video.key ? () => downloadAttachment(video) : undefined}
          saveLabel={t('chat.saveFile', { filename: video.filename })}
          externalUrl={video.url ?? mediaSrc(video)}
          externalLabel={t('chat.openExternalPlayer')}
        />
      ))}
    </div>
  )

  const openAttachmentImage = useCallback(
    (index: number) => {
      setGalleryItems(
        attachmentImages.map((attachment) => ({
          src: mediaSrc(attachment),
          filename: attachment.filename,
          mime: attachment.mime,
        })),
      )
      setGalleryIndex(index)
    },
    [attachmentImages],
  )

  const cancelPendingScroll = useCallback(() => {
    pendingScrollTop.current = null
    lastRestoredScrollTop.current = null
  }, [])

  const restorePendingScroll = useCallback(() => {
    const top = pendingScrollTop.current
    const container = textRef.current
    if (top === null || !container) return
    container.scrollTop = top
    lastRestoredScrollTop.current = container.scrollTop
    if (Math.abs(container.scrollTop - top) < 1) pendingScrollTop.current = null
  }, [])

  // Observe the whole content, so late-loading attachment images retry the
  // restore too, even when the iframe's measured height stays the same.
  useLayoutEffect(() => {
    const content = contentRef.current
    if (viewMode !== 'html' || !html || !content) return
    const observer = new ResizeObserver(restorePendingScroll)
    observer.observe(content)
    return () => observer.disconnect()
  }, [html, viewMode, restorePendingScroll])

  const saveScrollPosition = useCallback(() => {
    if (pendingScrollTop.current !== null) return
    const container = textRef.current
    if (container) readerScrollPositions.set(positionKey, container.scrollTop)
  }, [positionKey])

  const handleFrameScroll = useCallback(() => {
    const container = textRef.current
    if (!container) return
    if (pendingScrollTop.current !== null) {
      // Programmatic restores may be clamped. Any movement away from their
      // actual result belongs to the user, including scrollbar dragging.
      const lastTop = lastRestoredScrollTop.current
      if (lastTop !== null && Math.abs(container.scrollTop - lastTop) < 1) return
      cancelPendingScroll()
    }
    saveScrollPosition()
  }, [cancelPendingScroll, saveScrollPosition])

  const restoreScrollPosition = useCallback(() => {
    const top = readerScrollPositions.get(positionKey)
    const container = textRef.current
    if (top !== undefined && container) container.scrollTop = top
  }, [positionKey])

  useLayoutEffect(() => {
    return saveScrollPosition
  }, [saveScrollPosition])

  useLayoutEffect(cancelPendingScroll, [positionKey, html, cancelPendingScroll])

  const sanitizedHtml = useMemo(
    () => (html ? applyRemoteContentPolicy(stripTrackingPixels(html), allowRemote) : html),
    [html, allowRemote],
  )

  useEffect(() => {
    setHoveredLink(null)
  }, [html, viewMode])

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

  const frameView = (): ReaderView => ({
    kind: 'reader',
    article,
    font: messageFont,
    theme: readerTheme,
    viewportHeight: window.innerHeight,
  })

  const handleReport = (report: FrameReport) => {
    if (report.type === 'height') setFrameHeight(report.height)
    if (report.type !== 'ready') return
    pendingScrollTop.current = readerScrollPositions.get(positionKey) ?? null
    requestAnimationFrame(restorePendingScroll)
  }

  useEffect(() => {
    const resized = () => frameRef.current?.post({ type: 'viewport', height: window.innerHeight })
    window.addEventListener('resize', resized)
    return () => window.removeEventListener('resize', resized)
  }, [])

  // The document is only rebuilt for new HTML, so repaint the live one when the
  // typography or theme settings change under it. One still loading starts with
  // what is current then.
  useEffect(() => frameRef.current?.post({ type: 'readerFont', font: messageFont }), [messageFont])
  useEffect(() => frameRef.current?.post({ type: 'readerTheme', theme: readerTheme }), [readerTheme])

  useLayoutEffect(() => {
    if (viewMode !== 'plain' && html) return
    restoreScrollPosition()
    return saveScrollPosition
  }, [html, restoreScrollPosition, saveScrollPosition, viewMode])

  const gallery = galleryIndex !== null && galleryItems[galleryIndex] && (
    <Gallery
      items={galleryItems}
      index={galleryIndex}
      onIndexChange={setGalleryIndex}
      onClose={() => setGalleryIndex(null)}
    />
  )

  if (viewMode === 'plain' || !html) {
    return (
      <div
        ref={textRef}
        data-message-scroller
        tabIndex={-1}
        onScroll={saveScrollPosition}
        className="relative min-h-0 flex-1 overflow-y-auto bg-chat outline-none"
      >
        {header}
        <div className="max-w-[760px] stack-y-5 px-5 pb-10 pt-6">
          {attachmentImages.length > 0 && (
            <AttachmentImageGrid images={attachmentImages} onOpen={openAttachmentImage} />
          )}
          {videoPlayers}
          <div className="whitespace-pre-wrap break-words font-message text-[calc(0.9375rem*var(--me-message-scale))] leading-relaxed text-primary select-text tracking-[0.01em]">
            {text || (attachmentImages.length > 0 || attachmentVideos.length > 0 ? '' : '(no content)')}
          </div>
        </div>
        {footer}
        {gallery}
      </div>
    )
  }

  return (
    <div
      className="relative flex min-h-0 flex-1 flex-col"
      style={{ backgroundColor: readerTheme.pageBg }}
      onMouseLeave={() => setHoveredLink(null)}
    >
      <div
        ref={textRef}
        data-message-scroller
        tabIndex={-1}
        className="min-h-0 flex-1 overflow-y-auto outline-none"
        onScroll={handleFrameScroll}
      >
        <div ref={contentRef} className="flex flex-col">
          {header}
          <HtmlFrame
            ref={frameRef}
            html={sanitizedHtml ?? ''}
            attachments={attachments}
            title={title}
            className="w-full shrink-0 border-0"
            style={{ backgroundColor: readerTheme.pageBg, height: frameHeight }}
            view={frameView}
            onReport={handleReport}
            onOpenImage={openImage}
            onLinkHover={setHoveredLink}
            forwardContextMenu="except-images"
            allowRemoteImages={allowRemote}
            selectionMenu={selectionMenu}
          />
          {hasAttachments && (
            <div className="shrink-0 px-5 pb-6">
              <div className="max-w-[720px] stack-y-5">
                {attachmentImages.length > 0 && (
                  <AttachmentImageGrid images={attachmentImages} onOpen={openAttachmentImage} />
                )}
                {videoPlayers}
              </div>
            </div>
          )}
          {footer}
        </div>
      </div>
      <LinkHoverPreview url={hoveredLink} />
      {gallery}
    </div>
  )
}

function AttachmentImageGrid({ images, onOpen }: { images: Attachment[]; onOpen: (index: number) => void }) {
  const count = images.length
  const gridClass = count === 1 ? 'grid-cols-1' : count === 2 ? 'grid-cols-2' : 'grid-cols-3'
  const imageClass = count === 1 ? 'max-h-[60vh]' : 'h-44'

  return (
    <div className={`grid ${gridClass} gap-2`}>
      {images.map((image, index) => (
        <button
          key={`${image.filename}-${index}`}
          type="button"
          onClick={() => onOpen(index)}
          // Read by the reader's context menu to offer save/copy.
          {...attachmentDragProps(image)}
          data-media-key={image.key ?? undefined}
          data-media-src={mediaSrc(image)}
          title={image.filename}
          className="overflow-hidden rounded-lg border border-border bg-black/[0.03] cursor-zoom-in"
        >
          <img
            src={mediaSrc(image)}
            alt={image.filename}
            draggable={false}
            className={`w-full object-contain ${imageClass}`}
          />
        </button>
      ))}
    </div>
  )
}
