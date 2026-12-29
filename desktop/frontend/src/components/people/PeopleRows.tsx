import { useState } from 'react'
import { useValue } from '@legendapp/state/react'
import { Loader2, Users } from 'lucide-react'
import type { Chat, Correspondent } from '../../generated/protocol'
import { mixChats } from '../../lib/chatSources'
import { formatThreadDate } from '../../lib/date'
import { useTranslation } from '../../lib/i18n'
import { clsx } from '../../lib/utils'
import { chatKey, serviceOf } from '../../states/chats'
import { openChatBeside } from '../../states/chatTabs'
import {
  loadMorePeople,
  openPerson,
  people$,
  peopleListed,
  unreadPeopleOnly,
  person$,
  personKey,
  personPaneShown,
  reloadPeople,
} from '../../states/people'
import { accounts$ } from '../../states/accounts'
import { ui$ } from '../../states/ui'
import { Button } from '../button/Button'
import { ChatRow } from '../chats/ChatsList'
import { serviceName } from '../chats/labels'
import { EmptyState } from '../empty-state/EmptyState'
import { PersonAvatar } from './PersonAvatar'
import { PersonMenu, type PersonMenuAt } from './PersonMenu'

function PersonRow({
  person,
  active,
  onMenu,
}: {
  person: Correspondent
  active: boolean
  onMenu: (at: PersonMenuAt) => void
}) {
  const { t } = useTranslation()
  // As in lists of threads: a coloured account is a bar, any other its avatar.
  const account = useValue(() => accounts$.get().find((item) => item.id === person.account_id))
  const accountName = account && (account.display_name || account.email)
  const text = person.preview || person.subject || t('threads.noSubject')
  return (
    <button
      type="button"
      aria-current={active ? 'true' : undefined}
      onClick={() => openPerson(person)}
      onContextMenu={(event) => {
        event.preventDefault()
        // The menu key may come without a place.
        const { left, bottom } = event.currentTarget.getBoundingClientRect()
        const placed = event.clientX !== 0 || event.clientY !== 0
        onMenu({ x: placed ? event.clientX : left, y: placed ? event.clientY : bottom, person })
      }}
      title={[person.name, person.addr, accountName].filter(Boolean).join('\n')}
      className={clsx(
        'relative flex w-full cursor-pointer items-center gap-2.5 px-3 py-2.5 text-left text-primary transition-colors duration-150 select-none',
        'focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent/50',
        active ? 'bg-accent/[0.13] dark:bg-accent/20' : 'hover:bg-hover',
      )}
    >
      {account?.color && (
        <span
          data-account-color
          aria-hidden="true"
          className="absolute top-2 bottom-2 left-0.5 w-[3px] rounded-full"
          style={{ backgroundColor: account.color }}
        />
      )}
      <PersonAvatar person={person} account={account?.color ? undefined : account} size={38} />
      <span className="min-w-0 flex-1">
        <span className="flex items-center gap-1.5">
          <span className={clsx('min-w-0 truncate text-[0.8125rem]', person.unread ? 'font-semibold' : 'font-medium')}>
            {person.name || person.addr}
          </span>
          <span className="ml-auto shrink-0 text-[0.6875rem] text-secondary">{formatThreadDate(person.date)}</span>
        </span>
        <span className="mt-0.5 flex items-center gap-1.5">
          <span className="min-w-0 flex-1 truncate text-xs text-secondary">
            {person.outgoing ? t('people.you', { text }) : text}
          </span>
          {person.unread > 0 && (
            <span className="flex h-4.5 min-w-4.5 shrink-0 items-center justify-center rounded-full bg-accent-badge px-1.5 text-[0.625rem] font-semibold leading-none text-white">
              {person.unread > 999 ? '999+' : person.unread}
            </span>
          )}
        </span>
      </span>
    </button>
  )
}

/** The rows of a smart folder that lists people, with the chats it has too. */
export function PeopleRows({ chats, openChatKey }: { chats: Chat[]; openChatKey: string }) {
  const { t } = useTranslation()
  const { list, more, loading, error } = useValue(people$)
  const listed = useValue(peopleListed)
  const [menu, setMenu] = useState<PersonMenuAt | null>(null)
  const unreadOnly = useValue(unreadPeopleOnly)
  const narrowed = !!useValue(ui$.query).trim() || unreadOnly
  const open = useValue(() => {
    const person = personPaneShown() && person$.open.get()
    return person ? personKey(person) : undefined
  })
  const kept = useValue(() => {
    const person = person$.account.get() === ui$.selectedAccount.get() && person$.open.get()
    return person ? personKey(person) : undefined
  })
  // One read by now is listed only for as long as their conversation is open.
  const people = unreadOnly ? list.filter((person) => person.unread > 0 || personKey(person) === kept) : list
  const rows = mixChats(listed ? people : [], chats, listed && more)

  if (rows.length === 0) {
    if (!listed || (loading && error))
      return (
        <div className="flex h-full items-center justify-center" role="status" aria-label={t('common.loading')}>
          <Loader2 size={28} className="animate-spin text-secondary/70" />
        </div>
      )
    if (error)
      return (
        <EmptyState
          icon={Users}
          title={t('people.loadFailed')}
          action={
            <Button variant="secondary" size="sm" className="mt-4" onClick={() => void reloadPeople()}>
              {t('chat.retry')}
            </Button>
          }
        />
      )
    return (
      <EmptyState
        icon={Users}
        title={t(narrowed ? 'people.noMatch' : 'people.empty')}
        text={t(narrowed ? 'empty.adjustSearchFilter' : 'people.emptyText')}
      />
    )
  }
  return (
    <>
      {menu && <PersonMenu at={menu} onClose={() => setMenu(null)} />}
      {rows.map((row) =>
        'addr' in row ? (
          <div key={`person:${personKey(row)}`} className="border-b border-border/40">
            <PersonRow person={row} active={personKey(row) === open} onMenu={setMenu} />
          </div>
        ) : (
          <div key={chatKey(row)} className="border-b border-border/40">
            <ChatRow
              chat={row}
              active={chatKey(row) === openChatKey}
              service={serviceName(serviceOf(row.account_id))}
              onOpen={openChatBeside}
            />
          </div>
        ),
      )}
      {listed && more && (
        <button
          className="mx-3 my-3 flex h-9 shrink-0 cursor-pointer items-center justify-center rounded-lg border border-border text-xs font-semibold text-secondary transition-colors hover:bg-hover disabled:cursor-not-allowed disabled:opacity-60"
          disabled={loading}
          onClick={() => void loadMorePeople()}
        >
          {loading ? t('common.loading') : t('threads.actions.loadMore')}
        </button>
      )}
    </>
  )
}
