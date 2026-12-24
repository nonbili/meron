import { Columns3, Pause, BellOff, KeyRound, Rss } from 'lucide-react'
import { useSortable } from '@dnd-kit/sortable'
import { CSS } from '@dnd-kit/utilities'
import { useValue } from '@legendapp/state/react'
import type { DragEvent, KeyboardEvent } from 'react'
import type { ChatAccount } from '../../generated/protocol'
import type { Account } from '../../types'
import { mediaUrl } from '../../lib/composerMedia'
import { useTranslation } from '../../lib/i18n'
import { isLocalAccountId, unifiedAccounts } from '../../states/accounts'
import { settings$, type KanbanBoard } from '../../states/settings'
import { mail$ } from '../../states/mail'
import { inboxUnread } from '../../states/mailFolders'
import { boardUnreadCount } from '../../lib/boardUnread'
import { chatsUnread } from '../../states/chats'
import { Avatar } from '../avatar/Avatar'
import { AccountAvatar } from '../avatar/AccountAvatar'
import { serviceName, useChatLabels } from '../chats/labels'
import { ServiceBadge } from '../chats/ServiceIcon'
import { UnreadCountBadge } from './UnreadCountBadge'
import { accountRailStatusKey } from './accountRailStatus'

function accountLabel(account: { display_name: string; email: string }) {
  return account.display_name || account.email
}

function sortableStyle(
  transform: ReturnType<typeof useSortable>['transform'],
  transition: string | undefined,
  isDragging: boolean,
) {
  return {
    transform: CSS.Translate.toString(transform),
    transition: isDragging ? 'none' : transition,
    zIndex: isDragging ? 10 : undefined,
    opacity: isDragging ? 0.5 : undefined,
    pointerEvents: isDragging ? ('none' as const) : undefined,
  }
}

/** Enter opens a tile, unless it is being moved; Space picks it up. */
function openOnEnter(
  onSelect: () => void,
  isDragging: boolean,
  listeners: ReturnType<typeof useSortable>['listeners'],
) {
  return (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key === 'Enter' && !isDragging) onSelect()
    else listeners?.onKeyDown?.(event)
  }
}

/** The pill at the rail's edge: a stub on hover, full height when active. */
export const railIndicator = (active: boolean) => (
  <div
    className={`absolute left-0 top-1/2 -translate-y-1/2 w-1 rounded-r bg-accent transition-[height] duration-200 ease-out ${
      active ? 'h-8' : 'h-0 group-hover:h-5'
    }`}
  />
)

/** Rail tiles are round at rest and square up when hovered or active. */
export const railTileShape = (active: boolean) =>
  `transition-all duration-200 ease-out ${active ? 'rounded-2xl' : 'rounded-[20px] group-hover:rounded-2xl'}`

interface SortableBoardProps {
  shortcut?: string
  board: Pick<KanbanBoard, 'id' | 'name' | 'avatarUrl' | 'columns' | 'showUnreadBadge'>
  active: boolean
  onSelect: () => void
  onContextMenu: (e: React.MouseEvent) => void
}

// The board's unread count when its badge is switched on, else 0. Counts come
// from the folder caches, which useAppEffects keeps filled and synced while the
// badge is on, so a board that isn't open has a current number too. A tile with
// its badge off subscribes to nothing, and one with it on re-renders only when
// the number changes.
function useBoardUnread(board: SortableBoardProps['board']): number {
  return useValue(() =>
    board.showUnreadBadge === true
      ? boardUnreadCount(
          board.columns,
          mail$.foldersByAccount.get(),
          unifiedAccounts().map((account) => account.id),
        ) + chatsUnread(board.columns)
      : 0,
  )
}

export function SortableBoard({ board, active, onSelect, onContextMenu, shortcut }: SortableBoardProps) {
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({ id: board.id })
  const unreadCount = useBoardUnread(board)

  return (
    <div
      ref={setNodeRef}
      style={sortableStyle(transform, transition, isDragging) as any}
      {...attributes}
      {...listeners}
      onKeyDown={openOnEnter(onSelect, isDragging, listeners)}
      onClick={onSelect}
      onContextMenu={onContextMenu}
      className="relative w-full flex justify-center group cursor-pointer"
      title={board.name + (shortcut ? ` (${shortcut})` : '')}
    >
      {railIndicator(active)}
      {/* The badge sits on this wrapper, as on account tiles, so it stays
          full-opacity while an inactive board's image is dimmed. */}
      <div className="relative">
        {board.avatarUrl ? (
          <div
            data-tooltip-anchor
            className={`flex h-10 w-10 items-center justify-center overflow-hidden ${railTileShape(active)} ${
              active ? '' : 'opacity-75 group-hover:opacity-100'
            }`}
          >
            <Avatar name={board.name} src={board.avatarUrl} size={40} className="!rounded-none pointer-events-none" />
          </div>
        ) : (
          <div
            data-tooltip-anchor
            className={`flex h-10 w-10 items-center justify-center ${railTileShape(active)} ${
              active
                ? 'bg-accent text-accent-label'
                : 'bg-sidenav-ink/10 text-sidenav-ink/60 group-hover:bg-sidenav-ink/20 group-hover:text-sidenav-ink'
            }`}
          >
            <Columns3 size={19} />
          </div>
        )}
        <UnreadCountBadge count={unreadCount} />
      </div>
    </div>
  )
}

interface SortableAccountProps {
  shortcut?: string
  account: Account
  active: boolean
  onSelect: () => void
  onContextMenu: (e: React.MouseEvent) => void
  onFeedDragOver?: (e: DragEvent<HTMLDivElement>, account: Account) => void
  onFeedDrop?: (e: DragEvent<HTMLDivElement>, account: Account) => void
}

export function SortableAccount({
  account,
  shortcut,
  active,
  onSelect,
  onContextMenu,
  onFeedDragOver,
  onFeedDrop,
}: SortableAccountProps) {
  const { t } = useTranslation()
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({ id: account.id })

  const isRSS = account.provider === 'rss' || account.auth_type === 'rss'
  const isLocal = isLocalAccountId(account.id)
  const needsReconnect = account.needs_reconnect === true
  const isPaused = account.paused ?? false
  const isMuted = account.muted ?? false
  const showUnreadBadge = useValue(settings$.showUnreadAccountBadge)
  const accountFolders = useValue(mail$.foldersByAccount[account.id])
  const unreadCount = showUnreadBadge ? inboxUnread(accountFolders) : 0
  const baseTooltip = isRSS
    ? account.display_name || t('accounts.rssFeeds')
    : isLocal
      ? `${account.display_name || t('accounts.local.name')} (${t('accounts.local.subtitle')})`
      : account.display_name
        ? `${account.display_name} (${account.email})`
        : account.email
  const statusKey = accountRailStatusKey(account)
  const stateLabel = statusKey ? t(statusKey) : ''
  const stateSuffix = stateLabel ? ` — ${stateLabel}` : ''

  return (
    <div
      ref={setNodeRef}
      style={sortableStyle(transform, transition, isDragging) as any}
      {...attributes}
      {...listeners}
      onKeyDown={openOnEnter(onSelect, isDragging, listeners)}
      onClick={onSelect}
      onContextMenu={onContextMenu}
      onDragOver={(event) => onFeedDragOver?.(event, account)}
      onDrop={(event) => onFeedDrop?.(event, account)}
      className="relative w-full flex justify-center group cursor-pointer"
      title={baseTooltip + stateSuffix + (shortcut ? ` (${shortcut})` : '')}
    >
      {railIndicator(active)}
      {/* Badges live on this wrapper, not the dimmed avatar div, so the unread
          count stays full-opacity for inactive accounts (matching the rail's
          other badges). */}
      <div className="relative">
        <div
          data-tooltip-anchor
          className={`relative flex h-10 w-10 items-center justify-center overflow-hidden ${railTileShape(active)} ${
            active || isPaused || needsReconnect ? '' : 'opacity-75 group-hover:opacity-100'
          }`}
        >
          <AccountAvatar
            accountId={account.id}
            name={accountLabel(account)}
            src={account.avatar_url}
            size={40}
            fallback={isRSS ? <Rss size={20} /> : undefined}
            className={`!rounded-none pointer-events-none transition-all ${
              isPaused || needsReconnect ? 'grayscale opacity-40' : ''
            }`}
          />
        </div>
        {(needsReconnect || isPaused || isMuted) && (
          <span
            className={`absolute -bottom-1 -right-1 flex h-[18px] w-[18px] items-center justify-center rounded-full text-white/90 ring-2 ring-sidenav ${
              needsReconnect ? 'bg-amber-600' : 'bg-black/60 text-white/80'
            }`}
            title={stateLabel}
          >
            {needsReconnect ? (
              <KeyRound size={10} />
            ) : isPaused ? (
              <Pause size={9} className="fill-current" />
            ) : (
              <BellOff size={9} />
            )}
          </span>
        )}
        <UnreadCountBadge count={unreadCount} />
      </div>
    </div>
  )
}

/** A chat account among the mail accounts, told apart by its service's mark. */
export function SortableChatAccount({
  account,
  shortcut,
  active,
  onSelect,
  onContextMenu,
}: {
  account: ChatAccount
  shortcut?: string
  active: boolean
  onSelect: () => void
  onContextMenu: (e: React.MouseEvent) => void
}) {
  const { t } = useTranslation()
  const label = useChatLabels()
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({ id: account.id })
  const showUnreadBadge = useValue(settings$.showUnreadAccountBadge)
  const quiet = account.paused ? 'paused' : account.muted && !account.signed_out ? 'muted' : null
  const status = account.signed_out
    ? label('signedOut')
    : [account.problem, quiet && t(`settings.account.${quiet}`)].filter(Boolean).join(' — ')
  const name = `${account.name} (${serviceName(account.service)})`
  return (
    <div
      ref={setNodeRef}
      style={sortableStyle(transform, transition, isDragging) as any}
      {...attributes}
      {...listeners}
      onKeyDown={openOnEnter(onSelect, isDragging, listeners)}
      onClick={onSelect}
      onContextMenu={onContextMenu}
      className="relative w-full flex justify-center group cursor-pointer"
      title={name + (status ? ` — ${status}` : '') + (shortcut ? ` (${shortcut})` : '')}
      aria-label={name}
      aria-current={active ? 'page' : undefined}
    >
      {railIndicator(active)}
      <div className="relative">
        <div
          data-tooltip-anchor
          className={`relative flex h-10 w-10 items-center justify-center overflow-hidden ${railTileShape(active)} ${
            active || account.paused || account.signed_out ? '' : 'opacity-75 group-hover:opacity-100'
          }`}
        >
          <Avatar
            name={account.name}
            src={account.avatar ? mediaUrl(account.avatar) : undefined}
            size={40}
            className={`!rounded-none pointer-events-none transition-all ${
              account.paused || account.signed_out ? 'grayscale opacity-40' : ''
            }`}
          />
        </div>
        <ServiceBadge service={account.service} />
        {account.signed_out && (
          <span className="absolute -bottom-1 -left-1 flex h-[18px] w-[18px] items-center justify-center rounded-full bg-amber-600 text-white/90 ring-2 ring-sidenav">
            <KeyRound size={10} />
          </span>
        )}
        {quiet && (
          <span className="absolute -bottom-1 -left-1 flex h-[18px] w-[18px] items-center justify-center rounded-full bg-black/60 text-white/80 ring-2 ring-sidenav">
            {quiet === 'paused' ? <Pause size={9} className="fill-current" /> : <BellOff size={9} />}
          </span>
        )}
        <UnreadCountBadge count={showUnreadBadge ? account.unread : 0} />
      </div>
    </div>
  )
}
