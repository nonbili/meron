import { MoreHorizontal } from 'lucide-react'
import { useState } from 'react'
import { useValue } from '@legendapp/state/react'
import { useTranslation } from '../../lib/i18n'
import { printMail } from '../../lib/printMail'
import { accounts$ } from '../../states/accounts'
import { closeMessageTab, forwardMessage, patchTabMessage, replyToMessage, setTabViewMode } from '../../states/compose'
import { detectAliasFrom } from '../../states/composeReply'
import { deleteMessage } from '../../states/mailMoves'
import { mail$ } from '../../states/mailState'
import { normalizeSenderAddr, settings$ } from '../../states/settings'
import { thread$, type MessageContextMenuState } from '../../states/thread'
import type { Message, MessageTab } from '../../types'
import { Composer } from '../composer/Composer'
import { HtmlMessageView } from './HtmlMessageView'
import { ReaderViewMode } from './ReaderViewMode'
import { ReaderCorrespondents } from './ReaderCorrespondents'
import { RemoteContentButton } from './RemoteContentButton'
import { CryptoBadge } from '../crypto/CryptoBadge'
import { CryptoStrip } from '../crypto/CryptoStrip'
import { getMessageTranslationState, translatedBodyOf, translatedHtmlOf, translation$ } from '../../states/translation'
import { MessageTranslationBar } from './MessageTranslationControls'
import { ActionBar } from './ActionBar'
import { FrostedBand } from './FrostedBand'
import { MessageContextMenu } from './MessageContextMenu'
import {
  htmlHasRemoteMedia,
  isImage,
  isInlineMedia,
  isVideo,
  mediaFilename,
  imageSource,
  contextLinkUrl,
  messageSelection,
} from './messageHelpers'

// Renders the active reader/compose tab: a compose tab shows the Composer, a
// reader tab shows the message's subject, addresses and HTML/plain body in one
// scroll, under a floating bar and over floating reply/forward/delete actions.
export function ReaderTabView({ tab }: { tab: MessageTab }) {
  const { t } = useTranslation()
  const accounts = useValue(accounts$)
  const allowedSenders = useValue(settings$.remoteImageSenders)
  const revealedRemote = useValue(thread$.revealedRemote)
  const translationStates = useValue(translation$.states)
  const [menu, setMenu] = useState<ReaderMenuAt | null>(null)
  if (tab.kind === 'compose') {
    return <Composer key={tab.id} tabId={tab.id} />
  }
  const translationState = tab.message ? getMessageTranslationState(tab.message, translationStates) : null
  const translatedBody = translatedBodyOf(translationState)
  // The tab shows the message's own HTML body, which a translation can keep.
  const showsHtml = tab.viewMode === 'html' && !!tab.bodyHtml && tab.bodyHtml === tab.message?.body_html
  const translatedHtml = showsHtml ? translatedHtmlOf(translationState) : null

  // The body was baked when the thread was read, so the tab has to re-apply the
  // decision as it stands now: the account toggle, the sender allowlist, or a
  // reveal the user made on this message in the conversation.
  const account = accounts.find((acc) => acc.id === tab.accountId)
  const isRSS = account?.provider === 'rss' || account?.auth_type === 'rss'
  const sender = normalizeSenderAddr(tab.fromRaw ?? '')
  const encrypted = !!tab.message?.crypto?.encrypted
  const allowRemote =
    // Decrypted mail never loads remote content (audit: no network from
    // decrypted bodies), so the whole allowance is gated on !encrypted.
    !encrypted &&
    ((account?.load_remote_images ?? false) ||
      (!!sender && allowedSenders.includes(sender)) ||
      // `revealMessageRemote` copies a reveal onto the tab as it happens; the
      // session map still counts for a tab opened before the reveal.
      !!revealedRemote[tab.messageId] ||
      !!tab.revealRemote)
  // The same affordance the conversation offers, on the tab's own header: a tab
  // outlives the thread it was opened from, so it has to be able to reveal the
  // content itself.
  const remoteAttachments = (tab.attachments ?? []).filter(
    (a) => !isInlineMedia(a) && a.url && (isImage(a) || isVideo(a)),
  )
  const hiddenRemoteCount = allowRemote ? 0 : remoteAttachments.length
  const canRevealRemote =
    !encrypted && !allowRemote && (hiddenRemoteCount > 0 || (tab.viewMode === 'html' && !!tab.bodyHtml))
  const blockedRemote = canRevealRemote && (hiddenRemoteCount > 0 || htmlHasRemoteMedia(tab.bodyHtml))
  const actionBar = !isRSS && !!tab.message

  return (
    <div
      className="relative flex min-h-0 flex-1 flex-col"
      // Right-clicking the message, the email's frame included, opens its menu
      // as it does on a card; on a link, the link's; on a picture, save/copy.
      // A text selection keeps the native menu.
      onContextMenu={(event) => {
        // React bubbles events up from portals too: the image viewer and the
        // menu itself are not the message.
        if (!event.currentTarget.contains(event.target as Node)) return
        if (!tab.message) return
        const linkUrl = contextLinkUrl(event)
        const selection = messageSelection(event, event.currentTarget)
        if (selection) {
          event.preventDefault()
          setMenu({ x: event.clientX, y: event.clientY, tabId: tab.id, linkUrl, selection })
          return
        }
        if ((event.nativeEvent as { meronSelection?: string }).meronSelection !== undefined) return
        if (window.getSelection()?.toString().trim()) return
        // A cached picture: one in the email's frame (forwarded by HtmlFrame)
        // or an attachment's in the grid.
        const imageEl = (event.target as Element | null)?.closest?.('[data-media-key]') as HTMLElement | null
        const imageKey = (event.nativeEvent as { meronImageKey?: string }).meronImageKey ?? imageEl?.dataset.mediaKey
        const img = (event.target as Element | null)?.closest?.('img') as HTMLImageElement | null
        const frameImage =
          (event.nativeEvent as { meronImage?: MessageContextMenuState['image'] }).meronImage ??
          (img ? (imageSource(img.currentSrc || img.src) ?? undefined) : undefined)
        if (!imageKey && !frameImage && (event.target as Element | null)?.closest?.('img')) return
        event.preventDefault()
        const image = imageKey
          ? {
              key: imageKey,
              filename: mediaFilename(imageKey, tab.attachments),
              mime: tab.attachments?.find((att) => att.key === imageKey)?.mime,
            }
          : frameImage
        setMenu({ x: event.clientX, y: event.clientY, linkUrl, image, tabId: tab.id })
      }}
    >
      <HtmlMessageView
        key={tab.id}
        scrollKey={tab.id}
        title={tab.subject}
        html={translatedHtml ?? (translatedBody ? undefined : tab.bodyHtml)}
        text={translatedBody ?? tab.body}
        attachments={tab.attachments}
        viewMode={translatedBody && !translatedHtml ? 'plain' : tab.viewMode}
        allowRemote={allowRemote}
        article={isRSS}
        selectionMenu={!!tab.message}
        // The subject and addresses scroll away with the body, so a long Cc
        // list only costs its height at the top. They start clear of the
        // floating bar, in the body's own column.
        header={
          <div className="max-w-[760px] px-5 pt-16 select-text">
            <h1 className="break-words text-xl font-semibold leading-snug text-primary">
              {tab.subject || '(no subject)'}
            </h1>
            <ReaderCorrespondents
              tab={tab}
              account={account}
              isRSS={isRSS}
              remote={
                <>
                  <CryptoBadge
                    crypto={tab.message?.crypto}
                    accountId={tab.accountId ?? ''}
                    senderName={tab.message?.from_name ?? ''}
                    senderAddress={sender}
                  />
                  <RemoteContentButton
                    messageId={tab.messageId}
                    blocked={blockedRemote}
                    hiddenRemoteCount={hiddenRemoteCount}
                    canReveal={canRevealRemote}
                    allowed={allowRemote}
                    senderAddress={isRSS || encrypted ? '' : sender}
                  />
                </>
              }
            />
            {/* Decryption errors, key changes and the encryption offer, as in
                the conversation: a reader tab shows the same message. */}
            <div className="mt-3 empty:hidden">
              <CryptoStrip
                messageId={tab.message?.id ?? tab.messageId}
                crypto={tab.message?.crypto}
                accountId={tab.accountId ?? ''}
                accountAddress={account?.email ?? ''}
                recipientAddress={account && tab.message ? detectAliasFrom(tab.message, account) : ''}
                senderName={tab.message?.from_name ?? ''}
                senderAddress={sender}
              />
              {tab.message && translationState && (
                <MessageTranslationBar message={tab.message} state={translationState} html={showsHtml} />
              )}
            </div>
          </div>
        }
        // Room for the body's end to scroll clear of the floating actions.
        footer={actionBar && <div className="h-12" />}
      />
      <div className="absolute right-5 top-3 z-10 glass-pill flex items-center gap-1 rounded-full border border-border/40 p-1 shadow-float select-none">
        <ReaderViewMode mode={tab.viewMode} onChange={(mode) => setTabViewMode(tab.id, mode)} />
        {tab.message && (
          <button
            type="button"
            onClick={(event) => {
              const rect = event.currentTarget.getBoundingClientRect()
              setMenu({ x: rect.right, y: rect.bottom + 4, tabId: tab.id })
            }}
            className="flex h-8 w-8 items-center justify-center rounded-full text-secondary cursor-pointer hover:bg-hover hover:text-primary"
            title={t('common.more')}
            aria-label={t('chat.moreMessageActions')}
          >
            <MoreHorizontal size={16} />
          </button>
        )}
      </div>
      {actionBar && (
        <div className="pointer-events-none absolute inset-x-0 bottom-0 z-10">
          {/* From a line the bar covers, as under the quick reply. */}
          <FrostedBand fade="top" className="bottom-0 left-0 right-3 top-5" />
          <div className="relative px-3 pb-3 pt-1">
            <ActionBar
              message={tab.message!}
              forwardDisabled={!!tab.bodyMissing}
              onReply={() => replyToMessage(tab.message!)}
              onReplyAll={() => replyToMessage(tab.message!, true)}
              onForward={() => void forwardMessage(tab.message!)}
              onDelete={async () => {
                // The tab would otherwise go on showing a message that is gone.
                if (await deleteMessage(tab.message!)) void closeMessageTab(tab.id)
              }}
            />
          </div>
        </div>
      )}
      {/* The view is reused for the next tab when this one closes; a menu
          opened here must not act on that tab's message. */}
      {menu?.tabId === tab.id && tab.message && (
        <ReaderMessageMenu
          at={menu}
          tab={tab}
          message={tab.message}
          isRSS={isRSS}
          allowRemote={allowRemote}
          onClose={() => setMenu(null)}
        />
      )}
    </div>
  )
}

type ReaderMenuAt = {
  x: number
  y: number
  linkUrl?: string
  image?: MessageContextMenuState['image']
  selection?: string
  tabId: string
}

// The message card's menu, on the tab. It reads the message from the open
// thread while that is loaded, so a star or read change made anywhere shows;
// otherwise from the tab's own copy, which its changes are written back to.
function ReaderMessageMenu({
  at,
  tab,
  message,
  isRSS,
  allowRemote,
  onClose,
}: {
  at: ReaderMenuAt
  tab: MessageTab
  message: Message
  isRSS: boolean
  allowRemote: boolean
  onClose: () => void
}) {
  const live = useValue(() => mail$.messages.get().find((item) => item.id === message.id))
  return (
    <MessageContextMenu
      state={{ ...at, message: live ?? message, hideOpenInNewTab: true }}
      isRSS={isRSS}
      // Until the body arrives, forwarding or copying it would take an empty one.
      headerOnly={!!tab.bodyMissing}
      htmlView={tab.viewMode === 'html' && !!tab.bodyHtml && tab.bodyHtml === message.body_html}
      onClose={onClose}
      onMessageChange={(patch) => patchTabMessage(tab.id, patch)}
      onReply={() => replyToMessage(live ?? message)}
      // The tab's own body, with the remote content it shows right now.
      onPrint={() => void printMail(tab, allowRemote)}
      // The tab would otherwise go on showing a message that is gone.
      onDeleted={() => void closeMessageTab(tab.id)}
    />
  )
}
