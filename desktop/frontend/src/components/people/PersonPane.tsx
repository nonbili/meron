import { useValue } from '@legendapp/state/react'
import { ChevronLeft, Loader2, MessagesSquare, Users } from 'lucide-react'
import { useEffect, useMemo, useRef } from 'react'
import { useTranslation } from '../../lib/i18n'
import { accounts$ } from '../../states/accounts'
import { openThreadTab, openThreadTabById, replyToMessage } from '../../states/compose'
import { markPeopleRead } from '../../states/mailFlags'
import {
  changePersonMessage,
  loadOlderPersonMessages,
  loadPersonMessages,
  person$,
  personKey,
  type OpenPerson,
} from '../../states/people'
import { settings$ } from '../../states/settings'
import { thread$ } from '../../states/thread'
import { ui$ } from '../../states/ui'
import type { Account, Message } from '../../types'
import { AccountAvatar } from '../avatar/AccountAvatar'
import { Button } from '../button/Button'
import { IconButton } from '../button/IconButton'
import { buildGalleryItems } from '../chat/conversationMedia'
import { ConversationTabs } from '../chat/ConversationTabs'
import { Gallery } from '../chat/Gallery'
import { LinkHoverPreview } from '../chat/LinkHoverPreview'
import { MessageBubble } from '../chat/MessageBubble'
import { MessageContextMenu } from '../chat/MessageContextMenu'
import { messageMenuAt } from '../chat/messageMenuAt'
import { formatDateDivider } from '../chat/messageHelpers'
import { EmptyState } from '../empty-state/EmptyState'
import { PersonAvatar } from './PersonAvatar'

/** How close to the oldest message, in pixels, to get the ones before it. */
const NEAR_TOP = 400

/** All the mail exchanged with the person picked in a smart folder, as one
 *  conversation. Where the thread changes, a chip names it and opens it. */
export function PersonPane() {
  const { t } = useTranslation()
  const account = useValue(ui$.selectedAccount)
  const picked = useValue(person$.account)
  const open = useValue(person$.open)
  const mobilePane = useValue(ui$.mobilePane)
  const person = picked === account ? open : null
  return (
    <div
      className={`flex min-w-0 flex-1 flex-col overflow-hidden ${mobilePane === 'conversation' ? '' : 'max-[768px]:hidden'}`}
    >
      <ConversationTabs />
      {person ? (
        <OpenConversation key={personKey(person)} person={person} />
      ) : (
        <section className="min-h-0 flex-1 bg-chat">
          <EmptyState icon={Users} title={t('people.select')} text={t('people.selectText')} />
        </section>
      )}
    </div>
  )
}

function OpenConversation({ person }: { person: OpenPerson }) {
  const { t } = useTranslation()
  const { messages, accounts: mailAccounts, cursor, loading, loadingMore, error } = useValue(person$)
  const accounts = useValue(accounts$)
  const account = accounts.find((item) => item.id === person.account_id)
  const revealedRemote = useValue(thread$.revealedRemote)
  const allowedSenders = useValue(settings$.remoteImageSenders)
  const galleryIndex = useValue(thread$.galleryIndex)
  const hoveredLink = useValue(thread$.hoveredLink)
  const scroller = useRef<HTMLDivElement>(null)
  const { items, offsets } = useMemo(() => {
    const { galleryItems, galleryOffsets } = buildGalleryItems(messages, accounts, revealedRemote, allowedSenders)
    return { items: galleryItems, offsets: galleryOffsets }
  }, [messages, accounts, revealedRemote, allowedSenders])

  // What another conversation left open, and what this one would.
  useEffect(() => {
    const reset = () => {
      thread$.galleryIndex.set(null)
      thread$.hoveredLink.set(null)
      thread$.messageContextMenu.set(null)
    }
    reset()
    return reset
  }, [])

  const older = () => {
    const el = scroller.current
    if (el && !error && el.scrollHeight - el.clientHeight - Math.abs(el.scrollTop) < NEAR_TOP)
      void loadOlderPersonMessages()
  }
  // A page may not fill the pane, and then there is nothing to scroll.
  useEffect(() => {
    const frame = requestAnimationFrame(older)
    return () => cancelAnimationFrame(frame)
  }, [messages.length, cursor, loading])

  return (
    <section className="relative flex min-h-0 flex-1 flex-col bg-chat">
      <header className="flex h-12 shrink-0 items-center gap-2.5 border-b border-border/60 bg-header px-4">
        <IconButton
          icon={ChevronLeft}
          label={t('buttons.back')}
          className="min-[769px]:hidden"
          onClick={() => ui$.mobilePane.set('threads')}
        />
        <PersonAvatar person={person} account={account} size={28} />
        <div className="min-w-0 select-text">
          <h2 className="truncate text-[0.8125rem] font-semibold text-primary">{person.name || person.addr}</h2>
          {(person.name || account) && (
            <p className="truncate text-[0.6875rem] text-secondary">
              {[person.name && person.addr, account && (account.display_name || account.email)]
                .filter(Boolean)
                .join(' · ')}
            </p>
          )}
        </div>
      </header>
      {messages.length === 0 ? (
        <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3">
          {error && !loading ? (
            <>
              <p className="text-sm text-secondary">{t('chat.threadLoadFailed')}</p>
              <Button variant="secondary" size="sm" onClick={() => void loadPersonMessages()}>
                {t('chat.retry')}
              </Button>
            </>
          ) : loading ? (
            <Loader2 size={28} className="animate-spin text-secondary/70" />
          ) : (
            <p className="text-sm text-secondary">{t('people.empty')}</p>
          )}
        </div>
      ) : (
        // Upside down, so that it stays at the newest message as bodies take
        // their height, and older ones coming in don't move the rest.
        <div
          ref={scroller}
          data-person-messages
          tabIndex={-1}
          onScroll={older}
          className="flex min-h-0 flex-1 flex-col-reverse overflow-y-auto px-3 py-4 outline-none [overflow-anchor:none]"
        >
          <div className="stack-y-4">
            {(cursor || error) && (
              <div className="flex justify-center">
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={loadingMore || loading}
                  onClick={() => void (cursor ? loadOlderPersonMessages() : loadPersonMessages())}
                >
                  {loadingMore ? t('common.loading') : error ? t('chat.retry') : t('threads.actions.loadMore')}
                </Button>
              </div>
            )}
            {messages.map((message, index) => (
              <TimelineMessage
                key={message.id}
                message={message}
                previous={messages[index - 1]}
                galleryOffset={offsets.get(message.id) ?? 0}
                account={
                  mailAccounts.length > 1 ? accounts.find((account) => account.id === message.account_id) : undefined
                }
              />
            ))}
          </div>
        </div>
      )}
      <TimelineMessageMenu />
      <div className="pointer-events-none absolute inset-x-0 bottom-0 z-30">
        <LinkHoverPreview url={hoveredLink} />
      </div>
      {galleryIndex !== null && items[galleryIndex] && (
        <Gallery
          items={items}
          index={galleryIndex}
          onIndexChange={(index) => thread$.galleryIndex.set(index)}
          onClose={() => thread$.galleryIndex.set(null)}
        />
      )}
    </section>
  )
}

/** The message's own menu, whose changes are to the copy shown here. */
function TimelineMessageMenu() {
  const menu = useValue(thread$.messageContextMenu)
  if (!menu) return null
  const { message } = menu
  return (
    <MessageContextMenu
      state={menu}
      isRSS={false}
      onClose={() => thread$.messageContextMenu.set(null)}
      onMessageChange={(patch) => changePersonMessage(message.id, patch)}
      onMarkRead={() =>
        void markPeopleRead(person$.account.peek(), { person: person$.open.peek() ?? undefined, message })
      }
      onOpenThread={() => void openThreadTabById(message.thread_id, undefined, message.id)}
      // There is no reply box here.
      onReply={() => replyToMessage(message)}
      onDeleted={() => changePersonMessage(message.id, null)}
    />
  )
}

/** What tells a message's thread, whichever folder the message is in. */
const threadOf = (message: Message) =>
  `${message.account_id}\n${message.thread_id.slice(message.thread_id.lastIndexOf('#') + 1)}`

function TimelineMessage({
  message,
  previous,
  galleryOffset,
  account,
}: {
  message: Message
  previous: Message | undefined
  galleryOffset: number
  /** The message's account, where the conversation has mail in several. */
  account?: Account
}) {
  const { t } = useTranslation()
  const day = formatDateDivider(message.date)
  const newDay = !previous || formatDateDivider(previous.date) !== day
  const subject = message.subject || t('threads.noSubject')
  const accountName = account && (account.display_name || account.email)
  return (
    <div
      data-message-id={message.id}
      className="stack-y-4"
      onContextMenu={(event) => {
        const menu = messageMenuAt(event, message)
        if (menu) thread$.messageContextMenu.set(menu)
      }}
    >
      {newDay && (
        <div className="mx-auto w-max select-none rounded-full border border-border/30 bg-active px-3 py-1.2 text-center text-[0.6875rem] font-semibold uppercase tracking-wider text-secondary">
          {day}
        </div>
      )}
      {(!previous || threadOf(previous) !== threadOf(message)) && (
        <div className={`flex ${message.outgoing ? 'justify-end' : 'justify-start'}`}>
          <button
            type="button"
            title={[subject, accountName, t('people.openThread')].filter(Boolean).join('\n')}
            onClick={() => openThreadTab(message)}
            className="flex max-w-[70%] cursor-pointer items-center gap-1.5 rounded-full border border-border/40 bg-header px-2.5 py-1 text-[0.6875rem] font-medium text-secondary transition-colors hover:bg-hover hover:text-primary"
          >
            {account ? (
              <AccountAvatar
                accountId={account.id}
                name={account.display_name || account.email}
                src={account.avatar_url}
                size={16}
              />
            ) : (
              <MessagesSquare size={12} className="shrink-0" aria-hidden="true" />
            )}
            <span className="truncate">{subject}</span>
          </button>
        </div>
      )}
      <MessageBubble message={message} galleryOffset={galleryOffset} />
    </div>
  )
}
