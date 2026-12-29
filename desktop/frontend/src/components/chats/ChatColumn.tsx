import { useValue } from '@legendapp/state/react'
import { MessageCircle, Minus, X } from 'lucide-react'
import { useEffect } from 'react'
import { chatAccountOf, chatsIn } from '../../lib/chatSources'
import {
  accountLabel,
  chatColumnTitle,
  columnDropTargetClass,
  columnSearchActive,
  columnSearchHighlightClass,
  folderLabel,
} from '../../lib/kanbanData'
import { useTranslation } from '../../lib/i18n'
import { mediaUrl } from '../../lib/composerMedia'
import { clsx } from '../../lib/utils'
import { boardWallpaper } from '../../lib/wallpapers'
import { chatOnScreen, openChatBeside } from '../../states/chatTabs'
import { chatKey, chats$, newsIn, showArchivedChats, titleOf } from '../../states/chats'
import { kanban$, kanbanBoardColumnKey, kanbanColumnKey, removeKanbanColumn } from '../../states/kanban'
import type { KanbanColumn } from '../../states/kanban'
import { settings$ } from '../../states/settings'
import { Avatar } from '../avatar/Avatar'
import { IconButton } from '../button/IconButton'
import type { ColumnWrapper } from '../kanban/KanbanBoardColumn'
import { KanbanColumnMinimized } from '../kanban/KanbanColumnMinimized'
import { MoveColumnButton } from '../kanban/MoveColumnMenu'
import { ChatRow } from './ChatsList'
import { serviceName, useChatLabels } from './labels'
import { ServiceIcon } from './ServiceIcon'

/** Whose chats a column lists. */
export function ChatSourceAvatar({ accountId, size }: { accountId: string; size: number }) {
  const account = useValue(() => chats$.accounts.get().find(({ id }) => id === chatAccountOf(accountId)))
  if (!account) return <MessageCircle size={size * 0.7} className="shrink-0 text-secondary" aria-hidden="true" />
  return (
    <span className="relative shrink-0">
      <Avatar name={account.name} src={account.avatar ? mediaUrl(account.avatar) : undefined} size={size} />
      <span className="absolute -right-1 -bottom-1 rounded-full ring-2 ring-chats">
        <ServiceIcon service={account.service} size={size * 0.5} />
      </span>
    </span>
  )
}

/** A board column of an account's chats, or a space's. */
export function ChatColumn({
  boardId,
  column,
  wrapper,
}: {
  boardId: string
  column: KanbanColumn
  wrapper: ColumnWrapper
}) {
  const { t } = useTranslation()
  const label = useChatLabels()
  const key = kanbanColumnKey(column)
  const boardKey = kanbanBoardColumnKey(boardId, column)
  const list = useValue(chats$.list)
  const folders = useValue(chats$.folders)
  const accounts = useValue(chats$.accounts)
  const loadError = useValue(chats$.loadError)
  const selected = useValue(chatOnScreen)
  const width = useValue(settings$.kanbanColumnWidth)
  const minimized = !!useValue(settings$.kanbanMinimizedColumns)[boardKey]
  const overWallpaper = !!boardWallpaper(
    useValue(settings$.kanbanBoards).find((board) => board.id === boardId)?.wallpaper,
  )
  const unreadOnly = useValue(kanban$.globalFilter) === 'unread'
  const searchQuery = useValue(kanban$.searchQuery)
  const searchScope = useValue(kanban$.searchScope)
  const searching = columnSearchActive(key, searchQuery, searchScope)
  // The list may have been left at the archived ones.
  const archived = useValue(chats$.archived)
  useEffect(() => {
    if (archived) showArchivedChats(false)
  }, [archived])

  const chats = chatsIn(column, archived ? [] : (list ?? []), folders)
  const unread = chats.reduce((sum, chat) => sum + newsIn(chat), 0)
  const words = searchQuery.trim().toLowerCase()
  const shown = chats.filter(
    (chat) =>
      // The open one stays, though it is read by now.
      (!unreadOnly || chat.unread > 0 || chat.invited || chatKey(chat) === selected) &&
      (!searching || titleOf(label, chat).toLowerCase().includes(words)),
  )
  const heading = useValue(() => chatColumnTitle(column))
  const service = accounts.find(({ id }) => id === chatAccountOf(column.accountId))?.service
  // The heading leaves the service to the avatar, which so has to say it.
  const avatar = (
    <span
      className="flex shrink-0"
      title={accountLabel(column.accountId, [])}
      {...(service ? { role: 'img', 'aria-label': serviceName(service) } : {})}
    >
      <ChatSourceAvatar accountId={column.accountId} size={26} />
    </span>
  )
  if (minimized)
    return (
      <KanbanColumnMinimized
        boardId={boardId}
        column={column}
        wrapper={wrapper}
        chats={{ avatar, title: heading, unread }}
      />
    )

  const title = folderLabel(column, [], [], t)
  const gone = accounts.every(({ id }) => id !== chatAccountOf(column.accountId))
  const empty = !list || archived ? loadError || label('loading') : label(gone ? 'accountGone' : 'empty')
  return (
    <section
      ref={wrapper.setNodeRef}
      style={{ width, ...wrapper.style }}
      title={wrapper.dropRejection}
      aria-label={title}
      className={clsx(
        'relative flex h-full shrink-0 flex-col rounded-lg border transition-colors',
        columnSearchHighlightClass(searching, overWallpaper),
        columnDropTargetClass(wrapper.isOver || !!wrapper.isDragging, !!wrapper.dropRejection),
      )}
    >
      {wrapper.isOver && wrapper.dropRejection && (
        <div className="pointer-events-none absolute inset-x-3 top-1/2 z-20 -translate-y-1/2">
          <p className="rounded-xl border border-red-200 bg-red-50 p-3 text-center text-[0.6875rem] leading-relaxed font-medium text-red-600 shadow-sm dark:border-red-900/50 dark:bg-red-950/90 dark:text-red-400">
            {wrapper.dropRejection}
          </p>
        </div>
      )}
      <div
        ref={wrapper.setHandleRef}
        className="flex h-12 shrink-0 cursor-grab touch-none items-center gap-2 border-b border-border px-3 active:cursor-grabbing"
        title={t('kanban.actions.dragToReorderColumn')}
        onClick={wrapper.scrollIntoView}
        {...wrapper.dragHandle}
      >
        {avatar}
        <h3 className="min-w-0 truncate text-xs font-bold text-primary" title={accountLabel(column.accountId, [])}>
          {heading}
        </h3>
        {unread > 0 && (
          <span className="flex h-4.5 min-w-4.5 shrink-0 items-center justify-center rounded-full bg-unread-bg px-1.5 text-[0.625rem] leading-none font-semibold text-unread-text">
            {unread}
          </span>
        )}
        <div
          className="ml-auto flex shrink-0 items-center gap-1"
          title=""
          onClick={(event) => event.stopPropagation()}
          onPointerDown={(event) => event.stopPropagation()}
        >
          <IconButton
            icon={Minus}
            iconSize={15}
            label={t('kanban.actions.minimize')}
            size="sm"
            radius="lg"
            onClick={() => settings$.kanbanMinimizedColumns[boardKey].set(true)}
          />
          <MoveColumnButton boardId={boardId} column={column} />
          <IconButton
            icon={X}
            iconSize={14}
            label={t('kanban.actions.hideColumn')}
            size="sm"
            radius="lg"
            onClick={() => removeKanbanColumn(boardId, column)}
          />
        </div>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto rounded-b-[7px]">
        {shown.length ? (
          <ul>
            {shown.map((chat) => (
              <li key={chatKey(chat)}>
                <ChatRow chat={chat} active={chatKey(chat) === selected} service="" onOpen={openChatBeside} />
              </li>
            ))}
          </ul>
        ) : (
          <p className="px-4 py-8 text-center text-xs font-medium text-secondary">
            {chats.length ? t(searching ? 'chats.noResults' : 'kanban.emptyUnreadColumn') : empty}
          </p>
        )}
      </div>
    </section>
  )
}
