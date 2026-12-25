import { useValue } from '@legendapp/state/react'
import {
  AlertCircle,
  Archive,
  ArrowLeft,
  AtSign,
  BellOff,
  MessageCircle,
  Pin,
  Plus,
  Search,
  UserPlus,
  X,
} from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import type { CSSProperties, PointerEventHandler } from 'react'
import type { Chat, ChatFolder, ChatHit } from '../../generated/protocol'
import { formatThreadDate } from '../../lib/date'
import { errorMessage } from '../../lib/errors'
import { useTranslation } from '../../lib/i18n'
import { draftOf } from '../../states/chatDrafts'
import { useNarrowWindow } from '../../lib/useNarrowWindow'
import { clsx } from '../../lib/utils'
import {
  chatKey,
  chats$,
  isWaiting,
  listedAccount,
  newsIn,
  openChat,
  searchChats,
  serviceOf,
  showArchivedChats,
  titleOf,
} from '../../states/chats'
import { openChatTab, pickChat } from '../../states/chatTabs'
import { ui$ } from '../../states/ui'
import { Button } from '../button/Button'
import { IconButton } from '../button/IconButton'
import { EmptyState } from '../empty-state/EmptyState'
import { TextInput } from '../field/Field'
import { ChatAvatar } from './ChatAvatar'
import { useChatMenu } from './ChatMenu'
import { chatTitle, kindText, serviceName, useChatLabels, type ChatLabels } from './labels'

const SEARCH_DELAY_MS = 250
const SEARCH_AGAIN_MS = 1_000

/** A chat's newest message in a line. */
function previewText(label: ChatLabels, chat: Chat): string {
  const last = chat.last_message
  if (chat.invited) return label('invitedBy', { name: chat.invited_by })
  if (chat.request) return label('request')
  if (!last) return ''
  const words = last.text || kindText(label, last.kind)
  // To oneself, nobody else writes.
  const you = chat.to_self ? '' : label('you')
  const who = last.outgoing ? you : chat.kind === 'group' ? last.sender_name : ''
  return who && words ? `${who}: ${words}` : words
}

const rowClass = (active: boolean) =>
  clsx(
    'flex w-full cursor-pointer items-center gap-2.5 px-3 py-2.5 text-left text-primary transition-colors duration-150 select-none',
    'focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent/50',
    active ? 'bg-accent/[0.13] dark:bg-accent/20' : 'hover:bg-hover',
  )

function UnreadBadge({ count, quiet = false }: { count: number; quiet?: boolean }) {
  const label = useChatLabels()
  return (
    <span
      aria-label={label('unread', { count })}
      className={clsx(
        'flex h-4.5 min-w-4.5 shrink-0 items-center justify-center rounded-full px-1.5 text-[0.625rem] font-semibold leading-none text-white',
        quiet ? 'bg-secondary/60' : 'bg-accent-badge',
      )}
    >
      {count > 999 ? '999+' : count}
    </span>
  )
}

/** Stands for all the chats that wait for an answer, and opens their list. */
function RequestsRow({ chats, active }: { chats: Chat[]; active: boolean }) {
  const label = useChatLabels()
  const count = chats.reduce((sum, chat) => sum + newsIn(chat), 0)
  return (
    <button
      type="button"
      aria-current={active ? 'true' : undefined}
      onClick={() => chats$.requests.set(true)}
      className={rowClass(active)}
    >
      <span className="flex size-9.5 shrink-0 items-center justify-center rounded-full bg-accent/15 text-accent">
        <UserPlus size={17} aria-hidden="true" />
      </span>
      <span className="min-w-0 flex-1">
        <span className={clsx('block truncate text-[0.8125rem]', count ? 'font-semibold' : 'font-medium')}>
          {label('requests')}
        </span>
        <span className="mt-0.5 flex items-center gap-1.5">
          <span className="min-w-0 flex-1 truncate text-xs text-secondary">
            {chats.map((chat) => titleOf(label, chat)).join(', ')}
          </span>
          {count > 0 && <UnreadBadge count={count} />}
        </span>
      </span>
    </button>
  )
}

export function ChatRow({
  chat,
  active,
  service,
  onOpen = pickChat,
}: {
  chat: Chat
  active: boolean
  service: string
  onOpen?: (chat: Chat) => unknown
}) {
  const { t } = useTranslation()
  const label = useChatLabels()
  const typing = useValue(chats$.typing[chatKey(chat)])
  const title = titleOf(label, chat)
  const failed = chat.last_message?.state === 'failed'
  // The open one shows it where it is written.
  const draft = useValue(() => (active || !chat.can_send ? '' : draftOf(chat)))
  const unread = chat.invited ? 1 : chat.unread
  const { open, menu } = useChatMenu(chat, onOpen)
  const row = (
    <button
      type="button"
      aria-current={active ? 'true' : undefined}
      onClick={(event) => void (event.metaKey || event.ctrlKey ? openChatTab(chat) : onOpen(chat))}
      onDoubleClick={() => openChatTab(chat)}
      onMouseDown={(event) => {
        // Or it would begin to scroll.
        if (event.button === 1) event.preventDefault()
      }}
      onAuxClick={(event) => {
        if (event.button === 1) openChatTab(chat)
      }}
      onContextMenu={open}
      title={[title, service].filter(Boolean).join('\n')}
      className={rowClass(active)}
    >
      <ChatAvatar chat={chat} service={serviceOf(chat.account_id)} title={title} size={38} />
      <span className="min-w-0 flex-1">
        <span className="flex items-center gap-1.5">
          <span className={clsx('min-w-0 truncate text-[0.8125rem]', unread ? 'font-semibold' : 'font-medium')}>
            {title}
          </span>
          {chat.muted ? (
            <BellOff size={11} aria-label={label('muted')} className="shrink-0 text-secondary" />
          ) : (
            chat.mentions_only && (
              <AtSign size={11} aria-label={label('mentionsOnly')} className="shrink-0 text-secondary" />
            )
          )}
          <span className="ml-auto shrink-0 text-[0.6875rem] text-secondary">
            {chat.last_date > 0 && formatThreadDate(chat.last_date / 1000)}
          </span>
        </span>
        <span className="mt-0.5 flex items-center gap-1.5">
          <span
            className={clsx(
              'min-w-0 flex-1 truncate text-xs',
              failed ? 'text-rose-500' : typing === undefined ? 'text-secondary' : 'text-accent',
            )}
          >
            {failed ? (
              label('failed')
            ) : typing !== undefined ? (
              label('someoneTyping')
            ) : draft ? (
              <>
                <span className="text-rose-500">{t('chat.draft')}</span> {draft}
              </>
            ) : (
              previewText(label, chat)
            )}
          </span>
          {chat.unread_mentions > 0 && (
            <AtSign size={13} aria-label={label('mentioned')} className="shrink-0 text-accent" />
          )}
          {unread > 0 ? (
            <UnreadBadge count={unread} quiet={!newsIn(chat)} />
          ) : (
            chat.pinned && <Pin size={11} aria-label={label('pinned')} className="shrink-0 text-secondary" />
          )}
        </span>
      </span>
    </button>
  )
  return (
    <>
      {row}
      {menu}
    </>
  )
}

/** Messages with the words typed, looked up once the typing pauses. */
function useHits(query: string, account: string) {
  const [state, setState] = useState({ query: '', account: '', hits: [] as ChatHit[], error: '' })
  // How much had changed when the newest search began.
  const searched = useRef(0)
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined)
  const asked = JSON.stringify([account, query])
  const current = useRef(asked)
  current.current = asked
  const busy = useRef(false)
  const search = () => {
    busy.current = true
    searched.current = chats$.changes.peek()
    const wanted = () => current.current === asked
    searchChats(query, account)
      .then(
        (hits) => wanted() && setState({ query, account, hits, error: '' }),
        (error) => wanted() && setState({ query, account, hits: [], error: errorMessage(error, '') }),
      )
      .finally(() => {
        if (wanted()) busy.current = false
      })
  }
  useEffect(() => {
    busy.current = false
    clearTimeout(timer.current)
    if (query) timer.current = setTimeout(search, SEARCH_DELAY_MS)
    return () => clearTimeout(timer.current)
  }, [asked])
  const done = state.query === query && state.account === account
  // What was found may be gone since, and there may be more. Looked up now and
  // then, not each time: a first sync changes something all the while.
  useEffect(() => {
    if (!query || !done) return
    const again = setInterval(() => {
      if (!busy.current && searched.current !== chats$.changes.peek()) search()
    }, SEARCH_AGAIN_MS)
    return () => clearInterval(again)
  }, [asked, done])
  return { ...state, done }
}

/** The chats of one account or of all, in the thread list's place and width. */
export function ChatsList({
  width,
  onResizeStart,
}: {
  width?: number
  onResizeStart?: PointerEventHandler<HTMLDivElement>
}) {
  const { t } = useTranslation()
  const label = useChatLabels()
  const narrow = useNarrowWindow()
  const account = useValue(listedAccount)
  const everything = useValue(chats$.list)
  const all = account && everything ? everything.filter((chat) => chat.account_id === account.id) : everything
  const inFolder = (folder: ChatFolder, account_id: string, id: number) =>
    folder.account_id === account_id && folder.chat_ids.includes(id)
  // Those with something to show.
  const folders = useValue(chats$.folders).filter((folder) =>
    all?.some((chat) => inFolder(folder, chat.account_id, chat.id)),
  )
  const picked = useValue(chats$.folder)
  const folder = folders.find((folder) => chatKey(folder) === picked)
  const archived = useValue(chats$.archived)
  const waiting = archived ? [] : (all ?? []).filter(isWaiting)
  const requests = useValue(chats$.requests) && waiting.length > 0
  const inPicked = folder && all ? all.filter((chat) => inFolder(folder, chat.account_id, chat.id)) : all
  const list = requests ? waiting : inPicked
  // Once all are answered, a later one mustn't bring their list back.
  const answered = !!all && !waiting.length
  useEffect(() => {
    if (answered) chats$.requests.set(false)
  }, [answered])
  const loadError = useValue(chats$.loadError)
  const selected = useValue(chats$.selected)
  const accounts = useValue(chats$.accounts)
  const [typed, setTyped] = useState('')
  const query = typed.trim()
  const found = useHits(query, account?.id ?? '')
  // An account signed out of takes its messages along.
  const hits = found.hits.filter(
    (hit) =>
      (account ? hit.account_id === account.id : accounts.some(({ id }) => id === hit.account_id)) &&
      (!folder || inFolder(folder, hit.account_id, hit.chat_id)),
  )
  const here = account ? [account] : accounts
  const shown = query
    ? (list ?? []).filter((chat) => titleOf(label, chat).toLowerCase().includes(query.toLowerCase()))
    : (list ?? [])
  // A search finds them by name, and a space lists its own.
  const collapsed = !requests && !query && !folder && waiting.length > 0
  const rows = collapsed ? shown.filter((chat) => !isWaiting(chat)) : shown
  // Tells accounts apart, so one alone needs none.
  const accountName = (id: string) => {
    const one = !account && accounts.find((candidate) => candidate.id === id)
    return one ? `${serviceName(one.service)} · ${one.name}` : ''
  }

  return (
    <section
      aria-label={label('title')}
      className={clsx(
        'relative flex w-full shrink-0 flex-col bg-chats min-[769px]:w-[var(--thread-list-width)] min-[769px]:border-r min-[769px]:border-border/60',
        narrow && selected && 'max-[768px]:hidden',
      )}
      style={width ? ({ '--thread-list-width': `${width}px` } as CSSProperties) : undefined}
    >
      {onResizeStart && (
        <div
          className="absolute right-0 top-0 z-30 hidden h-full w-2 translate-x-1 cursor-col-resize min-[769px]:block"
          onPointerDown={onResizeStart}
          title={t('layout.resizeThreadList')}
        >
          <div className="mx-auto h-full w-px bg-transparent hover:bg-accent" />
        </div>
      )}
      <div className="flex h-12 shrink-0 items-center gap-1 border-b border-border/60 pl-4 pr-2">
        {(archived || requests) && (
          <IconButton
            label={label('back')}
            icon={ArrowLeft}
            size="sm"
            onClick={() => (requests ? chats$.requests.set(false) : showArchivedChats(false))}
          />
        )}
        <h2 className="min-w-0 flex-1 truncate text-[0.9375rem] font-semibold">
          {requests ? label('requests') : archived ? label('archived') : account?.name || label('title')}
        </h2>
        {!archived && !requests && here.some((one) => one.can_join) && (
          <IconButton label={label('joinChat')} icon={Plus} size="sm" onClick={() => chats$.joining.set(true)} />
        )}
        {!archived && !requests && (
          <IconButton label={label('archived')} icon={Archive} size="sm" onClick={() => showArchivedChats(true)} />
        )}
        <IconButton label={t('buttons.close')} icon={X} size="sm" onClick={() => ui$.chatsOpen.set(false)} />
      </div>
      {!requests && (
        <div className="relative shrink-0 px-3 py-2">
          <Search
            size={13}
            aria-hidden="true"
            className="pointer-events-none absolute top-1/2 left-5.5 -translate-y-1/2 text-secondary"
          />
          <TextInput
            type="search"
            surface="hover"
            value={typed}
            onChange={(event) => setTyped(event.target.value)}
            placeholder={label('search')}
            aria-label={label('search')}
            className="w-full pl-7.5!"
          />
        </div>
      )}
      {!requests && folders.length > 0 && (
        <div role="group" aria-label={label('folders')} className="flex shrink-0 gap-1.5 overflow-x-auto px-3 pb-2">
          {[undefined, ...folders].map((one) => (
            <button
              key={one ? chatKey(one) : ''}
              type="button"
              aria-pressed={one === folder}
              onClick={() => chats$.folder.set(one ? chatKey(one) : '')}
              className={clsx(
                'max-w-40 shrink-0 cursor-pointer truncate rounded-full px-2.5 py-1 text-xs font-medium transition-colors',
                one === folder ? 'bg-accent/15 text-accent' : 'bg-hover text-secondary hover:text-primary',
              )}
            >
              {one ? one.title : label('allChats')}
            </button>
          ))}
        </div>
      )}
      {here
        .filter((one) => one.trust === 'asked')
        .map((one) => (
          <div key={one.id} role="status" className="flex items-center gap-2 px-4 pt-1 pb-2 text-xs">
            <span className="min-w-0 flex-1">{label('verifyAsked', { name: one.name })}</span>
            <Button size="sm" variant="secondary" onClick={() => chats$.verifying.set(one.id)}>
              {label('compare')}
            </Button>
          </div>
        ))}
      {here
        .filter((one) => one.problem)
        .map((one) => (
          <p key={one.id} role="status" className="px-4 pt-1 pb-2 text-xs text-rose-500">
            {serviceName(one.service)} ({one.name}): {one.signed_out ? label('signedOut') : one.problem}
          </p>
        ))}
      {!list && (
        <div role={loadError ? 'alert' : 'status'} className="contents">
          <EmptyState icon={loadError ? AlertCircle : MessageCircle} title={loadError || label('loading')} />
        </div>
      )}
      {list?.length === 0 && !query && (
        <EmptyState icon={MessageCircle} title={label(archived ? 'emptyArchived' : 'empty')} />
      )}
      {list && (list.length > 0 || query) && (
        <div className="min-h-0 flex-1 overflow-y-auto">
          <ul>
            {collapsed && (
              <li>
                <RequestsRow chats={waiting} active={waiting.some((chat) => chatKey(chat) === selected)} />
              </li>
            )}
            {rows.map((chat) => (
              <li key={chatKey(chat)}>
                <ChatRow chat={chat} active={chatKey(chat) === selected} service={accountName(chat.account_id)} />
              </li>
            ))}
          </ul>
          {query && hits.length > 0 && (
            <>
              <h3 className="px-4 pt-3 pb-1 text-[0.6875rem] font-semibold text-secondary">{label('messages')}</h3>
              <ul>
                {hits.map((hit) => (
                  <li key={`${hit.account_id}:${hit.message_id}`}>
                    <button
                      type="button"
                      className={rowClass(false)}
                      onClick={() => void openChat({ account_id: hit.account_id, id: hit.chat_id }, hit.message_id)}
                    >
                      <span className="min-w-0 flex-1">
                        <span className="flex items-center gap-1.5">
                          <span className="min-w-0 flex-1 truncate text-[0.8125rem] font-medium">
                            {chatTitle(label, serviceOf(hit.account_id), hit.chat_title, hit.to_self)}
                          </span>
                          <span className="shrink-0 text-[0.6875rem] text-secondary">
                            {formatThreadDate(hit.date / 1000)}
                          </span>
                        </span>
                        <span className="mt-0.5 line-clamp-2 text-xs break-words text-secondary">
                          {hit.sender_name && `${hit.sender_name}: `}
                          {hit.text}
                        </span>
                      </span>
                    </button>
                  </li>
                ))}
              </ul>
            </>
          )}
          {query && found.done && !shown.length && !hits.length && (
            <p role="status" className="px-4 py-6 text-center text-xs text-secondary">
              {found.error || label('noResults')}
            </p>
          )}
        </div>
      )}
    </section>
  )
}
