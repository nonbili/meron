import { useEffect, useRef, useState } from 'react'
import { useValue } from '@legendapp/state/react'
import type { MouseEvent } from 'react'
import { useTranslation } from '../../lib/i18n'
import { AlertCircle, Check, ChevronDown, ExternalLink, Loader2, MoreHorizontal, SmilePlus, Star } from 'lucide-react'

import { openDraftCompose, openMessageTab } from '../../states/compose'
import { retrySend } from '../../states/quickReplySend'
import { settings$ } from '../../states/settings'
import { thread$ } from '../../states/thread'
import type { Message } from '../../types'
import { targetWithin, useDismissOnOutside } from '../menu/useDismissOnOutside'
import { formatFullTimestamp, formatMessageStamp } from './messageHelpers'
import { ADDRESS_MENU, AddressRow } from './AddressList'
import { Avatar } from '../avatar/Avatar'
import { ForwardedMark } from './ForwardedMark'
import { RemoteContentButton } from './RemoteContentButton'
import { CryptoBadge } from '../crypto/CryptoBadge'
import { MessageContent } from './MessageContent'
import { BodyToggleContext, type BodyToggleSlot } from './longBodyFold'
import type { SenderGutter } from './senderGutters'
import { useMessageView } from './useMessageView'

// The bubble's horizontal chrome: p-3.5 on both sides is rem-based, so it scales with
// the interface size; the two 1px borders and a pixel of slack (so a line measured
// at max-content never wraps on rounding) do not.
const BUBBLE_CHROME = '1.75rem + 3px'
// How long an HTML bubble stays hidden waiting for its frame to report a width
// before it shows at full width anyway (a frame that never loads, say).
const NATURAL_WIDTH_WAIT_MS = 1000

interface MessageBubbleProps {
  message: Message
  // Index of this bubble's first image within the thread-wide gallery list.
  galleryOffset: number
  /** Set on incoming messages where several people wrote (see senderGutters). */
  senderGutter?: SenderGutter
}

export function MessageBubble({ message, galleryOffset, senderGutter }: MessageBubbleProps) {
  const { t } = useTranslation()
  const [metaOpen, setMetaOpen] = useState(false)
  // The overlay below is stacked with the list, so it lies under the composer
  // floating over it (MessagePane); a click that the overlay does not catch
  // has to close the panel from here.
  useDismissOnOutside(
    metaOpen,
    (target) => targetWithin(target, `.message-scroll, ${ADDRESS_MENU}`),
    () => setMetaOpen(false),
  )
  // What a short HTML body needs, so its bubble can hug it (see below): undefined
  // until the frame has reported, null for a body that fills the bubble.
  const [naturalWidth, setNaturalWidth] = useState<number | null | undefined>(undefined)
  const view = useMessageView(message)
  // The body's way to open or close itself, for a double-click on the header.
  const bodyToggle = useRef<BodyToggleSlot['current']>(null)
  const fullHeight = useValue(settings$.chatFullMessages)
  const scrollInside = useValue(settings$.chatScrollLongMessages)
  const {
    outgoing,
    isDraft,
    isRSS,
    useHtmlBody,
    recipientSummary,
    incomingRecipientSummary,
    fromRaw,
    toRaw,
    ccRaw,
    bccRaw,
    replyToRaw,
    replyToDiffers,
  } = view

  // Attached images and videos lay out against the bubble's width outside the
  // frame, so a bubble carrying them keeps its full width whatever its text needs.
  const hugsText = useHtmlBody && view.bubbleAttachmentImages.length === 0 && view.videos.length === 0
  // An unmeasured HTML bubble is laid out at full width but not painted: showing
  // it would flash it wide before it shrinks to its text. A frame measured before
  // reports its width ahead of the first paint, so this only holds a first open.
  const widthPending = hugsText && naturalWidth === undefined
  useEffect(() => {
    if (!widthPending) return
    const timer = window.setTimeout(() => setNaturalWidth((current) => current ?? null), NATURAL_WIDTH_WAIT_MS)
    return () => window.clearTimeout(timer)
  }, [widthPending])

  const openActionsMenu = (event: MouseEvent<HTMLButtonElement>, reactOnly = false) => {
    const rect = event.currentTarget.getBoundingClientRect()
    thread$.messageContextMenu.set({ x: rect.right, y: rect.bottom + 4, message, reactOnly })
  }
  const headerRef = useRef<HTMLDivElement | null>(null)
  // A press on the header, or on the bubble's padding above and beside it:
  // what reads as the header is all of the bubble's top. The header's
  // controls and its details panel keep their own double-click.
  const onHeader = (event: MouseEvent<HTMLDivElement>) => {
    const target = event.target
    const header = headerRef.current
    if (!(target instanceof Element) || !header) return false
    if (target.closest('button, a, [data-header-panel]')) return false
    if (header.contains(target)) return true
    return target === event.currentTarget && event.clientY < header.getBoundingClientRect().bottom
  }
  const openMessageOrDraftTab = () => {
    if (isDraft) {
      void openDraftCompose(message)
      return
    }
    openMessageTab(message)
  }

  return (
    <div
      className={`flex w-full animate-slide-up ${outgoing ? 'justify-end' : 'justify-start'} ${senderGutter ? 'relative pl-9' : ''}`}
    >
      {senderGutter === 'avatar' && (
        <span aria-hidden="true" data-sender-avatar className="absolute top-0 left-0">
          <Avatar name={view.avatarName} email={view.avatarEmail} src={view.avatarSrc} size={28} />
        </span>
      )}
      <div
        // A double-click on the header opens or closes the body; it selects no text.
        onMouseDown={(event) => {
          if (event.detail > 1 && onHeader(event)) event.preventDefault()
        }}
        onDoubleClick={(event) => {
          if (onHeader(event)) bodyToggle.current?.()
        }}
        style={
          hugsText && naturalWidth
            ? { width: `calc(${naturalWidth}px + ${BUBBLE_CHROME})` }
            : widthPending
              ? { visibility: 'hidden' }
              : undefined
        }
        className={`group/message-bubble relative ${useHtmlBody ? (hugsText && naturalWidth ? 'max-w-[70%] min-w-[260px]' : 'w-[70%] min-w-[100px]') : 'max-w-[70%] min-w-[100px]'} p-3.5 border transition-shadow duration-200 ${
          isDraft
            ? 'bg-bubble-out/55 text-bubble-out-text/80 border-dashed border-accent/45 rounded-2xl rounded-tr-sm shadow-none'
            : outgoing
              ? 'bg-bubble-out text-bubble-out-text border-border/35 rounded-2xl rounded-tr-sm shadow-bubble-out'
              : 'bg-bubble-in text-bubble-in-text border-border/40 rounded-2xl rounded-tl-sm shadow-bubble-in'
        }`}
      >
        <div className="absolute right-2 -top-3.5 z-20 flex items-center gap-1 rounded-full border border-border/40 bg-header/95 p-0.5 text-secondary opacity-0 shadow-sm transition-opacity group-hover/message-bubble:opacity-100 focus-within:opacity-100">
          {message.can_react && (
            <button
              type="button"
              title={t('chat.actions.react')}
              aria-label={t('chat.actions.react')}
              onClick={(event) => openActionsMenu(event, true)}
              className="flex h-6 w-6 items-center justify-center rounded-full hover:bg-hover hover:text-primary cursor-pointer transition-colors"
            >
              <SmilePlus size={13} />
            </button>
          )}
          <button
            type="button"
            title={isDraft ? t('chat.actions.openDraft') : t('threads.actions.openInNewTab')}
            aria-label={isDraft ? t('chat.actions.openDraft') : t('threads.actions.openInNewTab')}
            onClick={openMessageOrDraftTab}
            className="flex h-6 w-6 items-center justify-center rounded-full hover:bg-hover hover:text-primary cursor-pointer transition-colors"
          >
            <ExternalLink size={13} />
          </button>
          <button
            type="button"
            title={t('common.more')}
            aria-label={t('chat.moreMessageActions')}
            onClick={(event) => openActionsMenu(event)}
            className="flex h-6 w-6 items-center justify-center rounded-full hover:bg-hover hover:text-primary cursor-pointer transition-colors"
          >
            <MoreHorizontal size={14} />
          </button>
        </div>

        {/* Header: sender + optional meta toggle on the left, timestamp on the right */}
        <div ref={headerRef} className="relative flex items-center justify-between gap-2 mb-1.5">
          <div className="relative flex items-center gap-1 min-w-0">
            {!outgoing ? (
              <>
                <span className="text-[0.78125rem] font-bold text-accent select-none truncate tracking-wide">
                  {message.from_name || message.from_addr}
                </span>
                {/* Who else got it, so the reader sees a reply-all is called
                    for before opening the details. */}
                {incomingRecipientSummary && (
                  <span
                    title={[toRaw, ccRaw].filter(Boolean).join(', ')}
                    className="text-[0.6875rem] font-normal text-secondary/70 select-none truncate"
                  >
                    {t('chat.toRecipients', { recipients: incomingRecipientSummary })}
                  </span>
                )}
              </>
            ) : (
              recipientSummary && (
                <span
                  title={[toRaw, ccRaw].filter(Boolean).join(', ')}
                  className="text-[0.6875rem] font-normal text-secondary/70 select-none truncate"
                >
                  {t('chat.toRecipients', { recipients: recipientSummary })}
                </span>
              )
            )}
            {/* A feed item has no recipients, so the details panel could only
                repeat the feed name the header already shows. */}
            {!isRSS && (
              <button
                type="button"
                onClick={() => setMetaOpen((open) => !open)}
                title={metaOpen ? t('chat.hideDetails') : t('chat.showDetails')}
                className="flex items-center justify-center w-4 h-4 rounded text-secondary hover:text-primary hover:bg-black/[0.05] dark:hover:bg-white/[0.08] cursor-pointer transition-colors"
              >
                <ChevronDown size={12} className={`transition-transform ${metaOpen ? 'rotate-180' : ''}`} />
              </button>
            )}
          </div>
          <div className="flex items-center gap-1 text-[0.65625rem] text-secondary/80 select-none shrink-0">
            {isDraft && (
              <span className="rounded-full border border-accent/35 bg-accent/10 px-1.5 py-0.5 text-[0.59375rem] font-bold uppercase tracking-wide text-accent">
                {t('chat.draft')}
              </span>
            )}
            {message.starred && <Star size={11} className="fill-amber-500 text-amber-500" />}
            {message.forwarded && <ForwardedMark size={11} />}
            <CryptoBadge
              crypto={message.crypto}
              accountId={message.account_id}
              senderName={message.from_name}
              senderAddress={message.from_addr}
              size={14}
            />
            <RemoteContentButton
              messageId={message.id}
              blocked={view.blockedRemote}
              canReveal={view.canRevealRemote}
              allowed={view.remoteVisible}
              hiddenRemoteCount={view.hiddenRemoteCount}
              senderAddress={view.senderAddress}
              size={14}
            />
            <span title={formatFullTimestamp(message.date)}>
              {formatMessageStamp(message.date, view.showOriginalDate)}
            </span>
            {outgoing &&
              !isDraft &&
              (message.send_status === 'sending' ? (
                <Loader2 size={12} className="text-secondary/70 animate-spin" />
              ) : message.send_status === 'failed' ? (
                <button
                  type="button"
                  title={t('chat.failedToSendRetry')}
                  onClick={() => void retrySend(message.id)}
                  className="flex items-center gap-0.5 text-red-500 hover:text-red-600 cursor-pointer"
                >
                  <AlertCircle size={12} />
                  <span className="text-[0.625rem] font-semibold">{t('chat.retry')}</span>
                </button>
              ) : (
                <Check size={12} className="text-accent opacity-90" />
              ))}
          </div>
          {/* Anchored to the bubble edge, not the chevron: an outgoing bubble
              sits at the right of the pane, so opening rightwards pushed the
              panel past the viewport and gave the message list a horizontal
              scrollbar. Only an html bubble clamps to its own width: it is a
              fixed 70% of the pane, while a plain-text bubble shrinks to its
              content and would squeeze the addresses down to a few characters
              per line. */}
          {metaOpen && (
            <>
              <div data-header-panel className="fixed inset-0 z-40" onClick={() => setMetaOpen(false)} />
              <div
                data-header-panel
                className={`absolute top-full mt-1 z-50 w-[460px] max-w-[calc(100vw-48px)] max-h-[260px] overflow-y-auto stack-y-2 rounded-lg border border-border bg-chats p-3 shadow-xl text-secondary select-text ${
                  outgoing ? (useHtmlBody ? 'right-0 max-w-full' : 'right-0') : 'left-0'
                }`}
              >
                <AddressRow label={t('composer.fields.from')} rawList={fromRaw} />
                {toRaw && <AddressRow label={t('composer.fields.to')} rawList={toRaw} />}
                {ccRaw && <AddressRow label={t('composer.fields.cc')} rawList={ccRaw} />}
                {bccRaw && <AddressRow label={t('composer.fields.bcc')} rawList={bccRaw} />}
                {replyToDiffers && <AddressRow label={t('chat.replyTo')} rawList={replyToRaw!} />}
              </div>
            </>
          )}
        </div>

        <BodyToggleContext.Provider value={bodyToggle}>
          <MessageContent
            message={message}
            view={view}
            galleryOffset={galleryOffset}
            fullHeight={fullHeight}
            scrollInside={scrollInside}
            surface={isDraft ? 'draft' : 'bubble'}
            onNaturalWidth={hugsText ? setNaturalWidth : undefined}
          />
        </BodyToggleContext.Provider>
      </div>
    </div>
  )
}
