import { dateLocale } from '../../lib/dateLocale'
import { useValue } from '@legendapp/state/react'
import { ChevronLeft, Ellipsis, MessageCircle, PanelRight, Search, X } from 'lucide-react'
import { Fragment, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { Chat, ChatMessage } from '../../generated/protocol'
import {
  answerInvitation,
  answerRequest,
  chatKey,
  chats$,
  draftKey,
  hasMembers,
  hasOlder,
  isPaused,
  isSearchable,
  leaveChatAt,
  loadMissing,
  loadOlder,
  markOpenChatRead,
  openChat,
  openChatSearch,
  openThread,
  placeIn,
  setAtEnd,
  setChatAccount,
  stopSeeking,
  timeline$,
} from '../../states/chats'
import { closeChat, leaveChat } from '../../states/chatTabs'
import { settings$ } from '../../states/settings'
import { drafts$, keepDraft } from '../../states/chatDrafts'
import { attachToChat } from '../../states/chatFiles'
import { showToast, ui$ } from '../../states/ui'
import { useTranslation } from '../../lib/i18n'
import { wallpaperCss } from '../../lib/wallpapers'
import { threadWindowSession } from '../../lib/windowSession'
import { useFileDrop } from '../../lib/useFileDrop'
import { Button } from '../button/Button'
import { IconButton } from '../button/IconButton'
import { FLOATING_CARD } from '../chat/ComposerBox'
import {
  COMPOSER_OVERLAP_VAR,
  LIST_TOP_PADDING_PX,
  PINNED_HEADER_GAP_PX,
  TOOLBAR_CLEARANCE_PX,
  TOOLBAR_TOP_PX,
} from '../chat/conversationScroll'
import { ConversationTabs } from '../chat/ConversationTabs'
import { DetailsPane } from '../chat/DetailsPane'
import { DropOverlay } from '../chat/DropOverlay'
import { FrostedBand, GLASS_PILL } from '../chat/FrostedBand'
import { EmptyState } from '../empty-state/EmptyState'
import { ChatAvatar } from './ChatAvatar'
import { ChatBubble } from './ChatBubble'
import { ChatComposer, type Composing } from './ChatComposer'
import { useChatMenu } from './ChatMenu'
import { ChatSearch } from './ChatSearch'
import { MembersPanel } from './ChatPeople'
import { chatText, chatTitle, serviceName, useChatLabels } from './labels'

/** How close to the oldest message, in pixels, to get the ones before it. */
const NEAR_TOP = 400
/** How close to the newest message still counts as being at it. */
const NEAR_BOTTOM = 40
const HIGHLIGHT_MS = 2_000
const CLOSING_MS = 300
/** Messages of one sender this close together read as one turn. */
const TURN_MS = 5 * 60_000

/** The scroller starts at the newest message, and counts down from there. */
const isAtBottom = (scroller: HTMLElement) => Math.abs(scroller.scrollTop) < NEAR_BOTTOM

/** Whether a dialog or the like is over it. */
function isCovered(element: HTMLElement) {
  const { left, top, width, height } = element.getBoundingClientRect()
  const there = document.elementFromPoint?.(left + width / 2, top + height / 2)
  return !!there && !element.contains(there) && !there.contains(element)
}

const dayOf = (message: ChatMessage) => new Date(message.date).toDateString()

function dayLabel(ms: number) {
  const date = new Date(ms)
  const sameYear = date.getFullYear() === new Date().getFullYear()
  return date.toLocaleDateString(dateLocale(), {
    weekday: 'short',
    month: 'long',
    day: 'numeric',
    year: sameYear ? undefined : 'numeric',
  })
}

/** The open chat, in the conversation's place. */
export function ChatPane() {
  const label = useChatLabels()
  const selected = useValue(chats$.selected)
  const listed = useValue(() => chats$.list.get()?.find((chat) => chatKey(chat) === selected))
  const loaded = useValue(timeline$.chat)
  const thread = useValue(timeline$.thread)
  const chat = loaded && chatKey(loaded) === selected ? loaded : listed
  // The chats view takes the list away itself.
  const covered = useValue(() => !selected || (!ui$.chatsOpen.get() && ui$.mobilePane.get() !== 'conversation'))
  return (
    <div className={`flex min-w-0 flex-1 flex-col overflow-hidden ${covered ? 'max-[768px]:hidden' : ''}`}>
      <ConversationTabs />
      {selected ? (
        <OpenChat key={draftKey(selected, thread)} chat={chat} />
      ) : (
        <section className="min-h-0 flex-1 bg-chat">
          <EmptyState icon={MessageCircle} title={label('select')} />
        </section>
      )}
    </div>
  )
}

/** In the composer's place while the user hasn't answered. */
function Invitation({ chat }: { chat: Chat }) {
  const label = useChatLabels()
  const [busy, setBusy] = useState(false)
  const answer = async (accept: boolean) => {
    setBusy(true)
    await answerInvitation(chat, accept)
    setBusy(false)
  }
  return (
    <div className={`${FLOATING_CARD} flex flex-col items-center gap-3 px-4 py-4`}>
      <p className="text-center text-sm break-words">{label('invitation', { name: chat.invited_by })}</p>
      <div className="flex gap-2">
        <Button variant="secondary" disabled={busy} onClick={() => void answer(false)}>
          {label('decline')}
        </Button>
        <Button disabled={busy} onClick={() => void answer(true)}>
          {label('accept')}
        </Button>
      </div>
    </div>
  )
}

/** The same for a chat that a stranger began. */
function Request({ chat }: { chat: Chat }) {
  const label = useChatLabels()
  const [busy, setBusy] = useState(false)
  const group = chat.kind !== 'direct'
  const answer = async (choice: 'accept' | 'delete' | 'block') => {
    setBusy(true)
    await answerRequest(chat, choice)
    setBusy(false)
  }
  return (
    <div className={`${FLOATING_CARD} flex flex-col items-center gap-3 px-4 py-4`}>
      <p className="text-center text-sm break-words">
        {label(group ? 'requestGroup' : 'requestDirect', { name: chat.title || label('unknown') })}
      </p>
      <div className="flex gap-2">
        <Button variant="secondary" disabled={busy} onClick={() => void answer('block')}>
          {label('blockRequest')}
        </Button>
        <Button variant="secondary" disabled={busy} onClick={() => void answer('delete')}>
          {label(group ? 'leaveRequest' : 'deleteRequest')}
        </Button>
        <Button disabled={busy} onClick={() => void answer('accept')}>
          {label('acceptRequest')}
        </Button>
      </div>
    </div>
  )
}

/** In the composer's place while the account is disconnected. What was being
 *  written is still there afterwards. */
function Paused({ accountId }: { accountId: string }) {
  const label = useChatLabels()
  const [busy, setBusy] = useState(false)
  return (
    <div className={`${FLOATING_CARD} flex items-center justify-center gap-3 px-4 py-3`}>
      <p className="text-xs text-secondary">{label('paused')}</p>
      <Button
        size="sm"
        variant="secondary"
        disabled={busy}
        onClick={async () => {
          setBusy(true)
          await setChatAccount(accountId, { paused: false })
          setBusy(false)
        }}
      >
        {label('resume')}
      </Button>
    </div>
  )
}

/** A chat in which nothing can be done but reading. */
const onlyRead = (chat: Chat): Chat => ({
  ...chat,
  can_send: false,
  can_send_files: false,
  can_reply: false,
  can_react: false,
  can_edit: false,
  can_delete: false,
  can_delete_others: false,
  can_delete_for_me: false,
})

function OpenChat({ chat: listed }: { chat: Chat | undefined }) {
  const { t } = useTranslation()
  const label = useChatLabels()
  const beside = useValue(ui$.chatBeside)
  // Else its tab has the button.
  const tabs = useValue(settings$.conversationTabs)
  const paused = useValue(() => isPaused(listed?.account_id ?? ''))
  const chat = useMemo(() => (listed && paused ? onlyRead(listed) : listed), [listed, paused])
  const { chat: loaded, messages, next, missingNewest, loading, error, target, seeking, thread } = useValue(timeline$)
  const account = useValue(() => chats$.accounts.get().find((account) => account.id === chat?.account_id))
  const service = account?.service ?? ''
  const typing = useValue(() => (chat ? chats$.typing[chatKey(chat)].get() : undefined))
  const scroller = useRef<HTMLDivElement>(null)
  const footer = useRef<HTMLDivElement>(null)
  // An edit ends with leaving the chat; a reply waits there with its draft.
  const [editing, setEditing] = useState<ChatMessage | null>(null)
  // Everything below is of what is being written.
  const key = draftKey(useValue(timeline$.key), thread)
  const replyTo = useValue(() => drafts$.replies[key].get())
  const setReply = (message: ChatMessage | null) => {
    if (message) drafts$.replies[key].set(message)
    else drafts$.replies[key].delete()
    keepDraft(key)
  }
  // As it is now, if it is among those loaded.
  const reply = messages.find((message) => message.id === replyTo?.id) ?? replyTo
  useEffect(() => {
    const oldest = messages.at(-1)
    // Not known while it may be further back.
    if (!replyTo || loading || error || !loaded || (next && oldest && oldest.date >= replyTo.date)) return
    if (messages.some((message) => message.id === replyTo.id)) return
    // Deleted, or its time ran out.
    setReply(null)
    showToast(chatText('replyGone'), 'error')
  }, [messages, next, loading, error, loaded, replyTo])
  const composing = useMemo<Composing>(
    () => (editing ? { kind: 'edit', message: editing } : reply ? { kind: 'reply', message: reply } : null),
    [editing, reply],
  )
  const { dragging, mayBeLink, dropHandlers } = useFileDrop((files) => attachToChat(key, files), {
    enabled: !!chat?.can_send && chat.can_send_files && !editing,
    scope: key,
  })
  const [highlighted, setHighlighted] = useState(0)
  const [atBottom, setAtBottom] = useState(true)
  // A message in view and where, to keep it there when newer ones come in.
  const anchor = useRef<{ id: number; top: number }>(null)
  const low = useRef(true)
  // The width that place was seen at.
  const width = useRef(0)
  // Where the chat was left, until it is back there.
  const back = useRef(placeIn(chats$.selected.peek()))

  const show = (id: number) => {
    const element = scroller.current?.querySelector(`[data-message="${id}"]`)
    // A quoted message can be further back than what is loaded.
    if (!element) return void (chat && openChat(chat, id))
    element.scrollIntoView({ block: 'center' })
    setHighlighted(id)
  }
  useEffect(() => {
    if (!highlighted) return
    const timer = setTimeout(() => setHighlighted(0), HIGHLIGHT_MS)
    return () => clearTimeout(timer)
  }, [highlighted])
  useEffect(() => {
    if (!target) return
    show(target)
    timeline$.target.set(0)
  }, [target])

  const remember = () => {
    const element = scroller.current
    if (!element) return
    low.current = isAtBottom(element)
    const { top, height } = element.getBoundingClientRect()
    // Newest first, so near the end this looks at few.
    const rows = element.querySelectorAll<HTMLElement>('[data-message]')
    const row = [...rows].find((candidate) => candidate.getBoundingClientRect().top < top + height / 2)
    anchor.current = row ? { id: Number(row.dataset.message), top: row.getBoundingClientRect().top - top } : null
  }
  /** Put the message that was in view back to where it was. */
  const restore = () => {
    const element = scroller.current
    const place = back.current ?? (element && !isAtBottom(element) ? anchor.current : null)
    if (element && place) {
      const row = element.querySelector(`[data-message="${place.id}"]`)
      if (row) element.scrollTop += row.getBoundingClientRect().top - element.getBoundingClientRect().top - place.top
      if (row || !timeline$.loading.peek()) back.current = undefined
    }
    remember()
  }
  // The messages end above what floats over them. Before anything is painted.
  useLayoutEffect(() => {
    const element = footer.current
    if (!element) return
    const measure = () => scroller.current?.style.setProperty(COMPOSER_OVERLAP_VAR, `${element.offsetHeight}px`)
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(element)
    return () => observer.disconnect()
  }, [])

  useLayoutEffect(restore, [messages])
  useLayoutEffect(() => {
    const key = chats$.selected.peek()
    const within = thread ? { id: timeline$.threadFrom.peek(), thread } : undefined
    return () => {
      const place = back.current ?? (low.current ? undefined : (anchor.current ?? undefined))
      leaveChatAt(key, { within, place })
    }
  }, [])
  // The user went on from where the chat was left.
  const goOn = () => {
    back.current = undefined
    stopSeeking()
  }
  // Lines wrap anew when the members open beside the chat, or the window
  // changes. Before anything is painted, so that nothing is seen to move.
  useLayoutEffect(() => {
    const element = scroller.current
    if (!element) return
    width.current = element.clientWidth
    const observer = new ResizeObserver(() => {
      if (element.clientWidth === width.current) return remember()
      width.current = element.clientWidth
      restore()
    })
    observer.observe(element)
    return () => observer.disconnect()
  }, [])

  // Read means seen: at the end of the chat, in a window in use.
  const unread = chat?.unread ?? 0
  const newest = messages[0]?.id
  useEffect(() => {
    if (paused || thread || !unread || !atBottom || !newest || seeking || target) return
    let done = false
    const mark = () => {
      const element = scroller.current
      // Scrolling to a search result has moved it already, whatever `atBottom` says.
      if (done || !element || !document.hasFocus() || !isAtBottom(element) || isCovered(element)) return
      done = true
      stop()
      markOpenChatRead()
    }
    // Any of them can be the first sign that what covered the chat is gone.
    const signs = ['focus', 'pointermove', 'keyup'] as const
    const stop = () => signs.forEach((sign) => window.removeEventListener(sign, mark))
    signs.forEach((sign) => window.addEventListener(sign, mark))
    // A click may be what closes it, which takes a moment.
    let closing: ReturnType<typeof setTimeout>
    const click = () => {
      clearTimeout(closing)
      closing = setTimeout(mark, CLOSING_MS)
    }
    window.addEventListener('click', click)
    mark()
    return () => {
      stop()
      clearTimeout(closing)
      window.removeEventListener('click', click)
    }
  }, [paused, unread, atBottom, newest, seeking, target])

  const wallpaper = wallpaperCss(account?.wallpaper)
  const title = chatTitle(label, service, chat?.title ?? '', !!chat?.to_self)
  const { open: openMenu, menu } = useChatMenu(chat)
  const listsMembers = !!chat && hasMembers(chat)
  const membersOpen = useValue(() => !!chat && chats$.members.get() === chatKey(chat)) && listsMembers
  const searchable = isSearchable(chat) && !thread
  const searching = useValue(() => !!chat && chats$.searching.get() === chatKey(chat)) && searchable
  const gap = (before: number) =>
    !paused && (
      <div className="my-3 flex justify-center">
        <Button size="sm" variant="secondary" disabled={loading} onClick={() => void loadMissing(before)}>
          {label('loadMissing')}
        </Button>
      </div>
    )

  return (
    <div className="relative flex min-w-0 flex-1 overflow-hidden">
      <section
        aria-label={title}
        className={`relative isolate flex min-w-0 flex-1 flex-col ${wallpaper.className}`}
        style={wallpaper.style}
        {...dropHandlers}
        onWheel={goOn}
        onPointerDown={goOn}
        onKeyDown={goOn}
      >
        {menu}
        {/* Upside down, so that it stays at the newest message, and older ones
        coming in don't move the rest. */}
        <div
          ref={scroller}
          // Runs on behind the box floating over its end.
          className="flex min-h-0 flex-1 flex-col-reverse overflow-y-auto px-3 pb-[calc(0.5rem+var(--me-composer-overlap,0px))] [overflow-anchor:none]"
          style={{ scrollPaddingTop: TOOLBAR_CLEARANCE_PX, scrollPaddingBottom: `var(${COMPOSER_OVERLAP_VAR}, 0px)` }}
          onScroll={(event) => {
            const { scrollTop, scrollHeight, clientHeight } = event.currentTarget
            const up = Math.abs(scrollTop)
            setAtBottom(isAtBottom(event.currentTarget))
            setAtEnd(isAtBottom(event.currentTarget))
            // At another width the lines have wrapped anew already, and the place
            // is yet to be restored.
            if (event.currentTarget.clientWidth === width.current) remember()
            if (scrollHeight - clientHeight - up < NEAR_TOP && !error && (paused ? next : hasOlder(messages, next)))
              void loadOlder()
          }}
        >
          {missingNewest && gap(0)}
          {messages.map((message, index) => {
            const older = messages[index + 1]
            const newDay = !older || dayOf(older) !== dayOf(message)
            const first =
              newDay ||
              !!older.notice ||
              older.outgoing !== message.outgoing ||
              older.sender_id !== message.sender_id ||
              message.date - older.date > TURN_MS
            return (
              <Fragment key={message.id}>
                {chat && (
                  <ChatBubble
                    chat={chat}
                    service={service}
                    canDownload={!!account?.can_download}
                    paused={paused}
                    message={message}
                    first={first}
                    highlighted={highlighted === message.id}
                    onThread={thread || !message.thread ? undefined : () => void openThread(chat, message)}
                    onReply={() => {
                      setEditing(null)
                      setReply(message)
                    }}
                    onEdit={() => setEditing(message)}
                    onQuote={({ chat_id, message_id }) =>
                      chat_id === chat.id
                        ? show(message_id)
                        : void openChat({ account_id: chat.account_id, id: chat_id }, message_id)
                    }
                  />
                )}
                {newDay && (
                  <h3 className="mx-auto mt-3 rounded-full bg-raised px-3 py-0.5 text-[0.6875rem] font-medium text-secondary">
                    {dayLabel(message.date)}
                  </h3>
                )}
                {message.missing_before && (older ? gap(message.id) : !loading && gap(message.id))}
              </Fragment>
            )
          })}
          {loading && (
            <p role="status" className="py-3 text-center text-xs text-secondary">
              {label('loadingMore')}
            </p>
          )}
          {!loading && !messages.length && !error && !chat?.invited && (
            <EmptyState icon={MessageCircle} title={label('noMessages')} />
          )}
          {/* Not padding, which WebKit leaves out at this end. */}
          <div aria-hidden="true" className="shrink-0" style={{ height: LIST_TOP_PADDING_PX }} />
        </div>
        <FrostedBand
          edge="soft"
          fade="bottom"
          className="left-0 right-3 top-0 z-30"
          style={{ height: TOOLBAR_CLEARANCE_PX + PINNED_HEADER_GAP_PX }}
        />
        <header
          className="pointer-events-none absolute inset-x-0 top-0 z-40 flex items-start justify-between gap-2 pl-3 pr-5 select-none"
          style={{ paddingTop: TOOLBAR_TOP_PX }}
        >
          <div className={`${GLASS_PILL} min-h-[46px] min-w-0 pr-4 ${searching ? 'max-[768px]:hidden' : ''}`}>
            <IconButton
              icon={ChevronLeft}
              iconSize={20}
              label={label('back')}
              className={thread ? undefined : threadWindowSession ? 'hidden' : 'min-[769px]:hidden'}
              onClick={() => (thread && chat ? void openChat(chat, timeline$.threadFrom.peek()) : leaveChat())}
            />
            {beside && !tabs && (
              <IconButton
                icon={X}
                iconSize={18}
                label={t('buttons.close')}
                className="max-[768px]:hidden"
                onClick={closeChat}
              />
            )}
            <span className="ml-1 mr-1.5 flex shrink-0">
              <ChatAvatar chat={chat} service={service} title={title} size={28} />
            </span>
            <div className="min-w-0">
              <h2 className="truncate text-sm leading-tight font-semibold">{title}</h2>
              <p aria-live="polite" className="truncate text-[0.6875rem] leading-tight text-secondary">
                {thread
                  ? label('thread')
                  : typing === undefined
                    ? serviceName(service)
                    : typing
                      ? label('typing', { name: typing })
                      : label('someoneTyping')}
              </p>
            </div>
          </div>
          {(searchable || listsMembers || (openMenu && !thread)) && (
            <div
              className={`${GLASS_PILL} ${searching ? 'min-w-0 max-[768px]:flex-1 min-[769px]:shrink-0' : 'shrink-0'}`}
            >
              {searching ? (
                <ChatSearch chat={chat!} onShow={show} />
              ) : (
                searchable && <IconButton icon={Search} label={label('searchInChat')} onClick={openChatSearch} />
              )}
              {listsMembers && (
                <IconButton
                  icon={PanelRight}
                  label={label('members')}
                  active={membersOpen}
                  aria-expanded={membersOpen}
                  onClick={() => chats$.members.set(membersOpen ? '' : chatKey(chat))}
                />
              )}
              {openMenu && !thread && <IconButton icon={Ellipsis} label={label('more')} onClick={openMenu} />}
            </div>
          )}
        </header>
        {error && (
          <p
            role="alert"
            className={`${FLOATING_CARD} absolute inset-x-3 z-30 px-4 py-2 text-xs text-rose-500`}
            style={{ top: LIST_TOP_PADDING_PX }}
          >
            {error}
          </p>
        )}
        <div ref={footer} className="pointer-events-none absolute inset-x-0 bottom-0 z-10">
          <FrostedBand fade="top" className="bottom-0 left-0 right-3 top-5" />
          <footer className="relative px-3 pb-3 pt-1">
            {chat && paused && <Paused accountId={chat.account_id} />}
            {chat?.invited && !paused && <Invitation chat={chat} />}
            {chat?.request && !paused && <Request chat={chat} />}
            {chat && !chat.invited && !chat.request && !paused && (
              <ChatComposer
                chat={chat}
                thread={thread}
                composing={composing}
                onDone={(done) => {
                  // Another may have been picked while this one was being sent.
                  if (done.kind === 'edit') setEditing((now) => (now === done.message ? null : now))
                  else if (drafts$.replies[key].peek()?.id === done.message.id) setReply(null)
                }}
                onSent={() => scroller.current?.scrollTo?.({ top: 0 })}
              />
            )}
          </footer>
        </div>
        {dragging && <DropOverlay passThrough={mayBeLink} />}
      </section>
      <DetailsPane open={membersOpen} onClose={() => chats$.members.set('')} label={label('members')}>
        {chat && <MembersPanel chat={chat} />}
      </DetailsPane>
    </div>
  )
}
