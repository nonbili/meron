import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { CSSProperties, MouseEvent as ReactMouseEvent, PointerEvent as ReactPointerEvent } from 'react'
import type { Message } from '../../types'
import { useTranslation } from '../../lib/i18n'
import { useSortable } from '@dnd-kit/sortable'
import { CSS } from '@dnd-kit/utilities'
import { Loader2, Minus, Pause, Plus, Rss, Search } from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { clsx } from '../../lib/utils'
import { accounts$ } from '../../states/accounts'
import { openAddFeed } from '../../states/feeds'
import { mail$ } from '../../states/mail'
import { exportFolderAsEml } from '../../states/emlExport'
import {
  deletableFolder,
  deleteFolder,
  promptNewFolder,
  renameFolder,
  emptiableFolder,
  emptyFolder,
  folderMatches,
  isDraftFolder,
} from '../../states/mailFolders'
import {
  clearBulkSelection,
  isWailsDesktopRuntime,
  setBulkSelection,
  toggleBulkSelection,
  ui$,
  type BulkSelectionItem,
} from '../../states/ui'
import {
  kanbanBoardColumnKey,
  kanbanColumnKey,
  kanban$,
  markColumnAllRead,
  editKanbanSearchColumn,
  removeKanbanColumn,
  saveKanbanSearchColumn,
  setKanbanPaneCard,
  switchKanbanColumnFolder,
  type KanbanColumn,
} from '../../states/kanban'
import { settings$ } from '../../states/settings'
import { filterThreads, isRssAccount } from '../../lib/threadActions'
import {
  accountLabel,
  columnDropTargetClass,
  columnEmptyText,
  columnSearchActive,
  columnSearchHighlightClass,
  folderLabel,
  activeKanbanColumnQuery,
  loadKanbanColumn,
  loadMoreKanbanColumn,
  syncKanbanColumn,
  mergeLabelFolders,
  refreshKanbanContextAction,
  isUnifiedStarredColumn,
  kanbanColumnUnreadCount,
  useFoldersByAccount,
} from '../../lib/kanbanData'
import { openThreadTab } from '../../states/compose'
import { ThreadActionsMenu, ThreadActionsMenuItems } from '../threads/ThreadActionsMenu'
import { ThreadContextMenu, type ThreadContextMenuController } from '../threads/ThreadContextMenu'
import { AccountAvatar } from '../avatar/AccountAvatar'
import { IconButton } from '../button/IconButton'
import { PICKER_POPUP_ATTRIBUTE } from '../field/TimeInput'
import { targetWithin } from '../menu/useDismissOnOutside'
import { FloatingContextMenu } from '../menu/FloatingContextMenu'
import { FolderSwitcher } from '../menu/FolderSwitcher'
import { ChatColumn } from '../chats/ChatColumn'
import { isChatSource } from '../../lib/chatSources'
import { KanbanThreadCard } from './KanbanThreadCard'
import { KanbanColumnMinimized } from './KanbanColumnMinimized'
import { MoveColumnItem } from './MoveColumnMenu'
import { BulkActionBar, type BulkActionBarHandle } from '../threads/BulkActionBar'
import { SearchOptions } from '../search/SearchOptions'
import { boardWallpaper } from '../../lib/wallpapers'
import { LOAD_MORE_THRESHOLD, useFillScroller } from '../../lib/useFillScroller'

// A board column is both a dnd-kit sortable item and a drop target; this bundles
// the wiring the column renderers need from those hooks.
export type ColumnWrapper = {
  setNodeRef: (node: HTMLElement | null) => void
  // The header that starts a drag. Registered so a key pressed on a button
  // inside it isn't taken for picking the column up.
  setHandleRef?: (node: HTMLElement | null) => void
  scrollIntoView: () => void
  /** A card (not another column) is being dragged over this column. */
  isOver: boolean
  /** This column is the one being dragged to a new slot. */
  isDragging?: boolean
  /** Why the card currently being dragged can't be dropped here, if it can't. */
  dropRejection?: string
  style?: CSSProperties
  // Header drag props for reordering.
  dragHandle?: Record<string, unknown>
}

// The handle's props, minus the presses that must not pick the column up. A
// menu opened from the handle is portaled out of it but still bubbles through it
// in React's tree, so a press inside one is never a drag. `ignoreButtons` also
// leaves the handle's own buttons alone, for a handle that is mostly controls.
function dragHandleProps(handle: Record<string, unknown> | undefined, ignoreButtons = false) {
  if (!handle) return undefined
  const start = handle.onPointerDown as ((event: ReactPointerEvent<HTMLElement>) => void) | undefined
  return {
    ...handle,
    onPointerDown: (event: ReactPointerEvent<HTMLElement>) => {
      const target = event.target as Element
      if (!event.currentTarget.contains(target)) return
      if (ignoreButtons && target.closest('button')) return
      start?.(event)
    },
  }
}

function KanbanColumnContent({
  boardId,
  column,
  wrapper,
  onMoveThread,
  onSearchColumn,
  threadMenu,
}: {
  boardId: string
  column: KanbanColumn
  wrapper: ColumnWrapper
  onMoveThread: (threadId: string, source: KanbanColumn, target: KanbanColumn) => void
  onSearchColumn: (column: KanbanColumn) => void
  threadMenu: ThreadContextMenuController
}) {
  const { t } = useTranslation()
  const key = kanbanColumnKey(column)
  const boardKey = kanbanBoardColumnKey(boardId, column)
  const accounts = useValue(accounts$)
  const folders = useValue(mail$.folders)
  const foldersByAccount = useFoldersByAccount()
  const allThreads = useValue(kanban$.threads)
  const allUnreadCounts = useValue(kanban$.unreadCounts)
  const allLoading = useValue(kanban$.loading)
  const allLoadingMore = useValue(kanban$.loadingMore)
  const allCursors = useValue(kanban$.cursors)
  const allAccountCursors = useValue(kanban$.accountCursors)
  const allFilters = useValue(kanban$.filters)
  const globalFilter = useValue(kanban$.globalFilter)
  const allAttachmentsOnly = useValue(kanban$.attachmentsOnly)
  const globalAttachmentsOnly = useValue(kanban$.globalAttachmentsOnly)
  const searchQuery = useValue(kanban$.searchQuery)
  const searchScope = useValue(kanban$.searchScope)
  const system = useValue(ui$.system)
  const bulkSelection = useValue(ui$.bulkSelection)
  const width = useValue(settings$.kanbanColumnWidth)
  const minimizedColumns = useValue(settings$.kanbanMinimizedColumns)
  const board = useValue(settings$.kanbanBoards).find((item) => item.id === boardId)
  const overWallpaper = !!boardWallpaper(board?.wallpaper)
  const boardColumns = board?.columns ?? []
  const readThreads = useValue(mail$.readThreads)
  const labelFolders = useMemo(() => mergeLabelFolders(folders, foldersByAccount), [folders, foldersByAccount])
  const rawThreads = allThreads[key] ?? []
  // A column's own filter, once set, wins over the board-wide switch; the global
  // filter is only the default for columns the user hasn't touched.
  const filterMode = allFilters[key] ?? globalFilter
  const attachmentsOnly = allAttachmentsOnly[key] ?? globalAttachmentsOnly
  // Keep a card visible (in place) only when opening it just changed its state —
  // e.g. selecting an unread card marks it read (tracked in readThreads) — not
  // merely because it's the open thread. So switching to Unread/Starred yields a
  // clean filtered list instead of pinning the currently-open conversation.
  const threads = filterThreads(rawThreads, filterMode, undefined, readThreads, attachmentsOnly)
  const unreadCount = kanbanColumnUnreadCount(column, allUnreadCounts[key], rawThreads)
  const hasUnread = unreadCount > 0
  const loading = allLoading[key] ?? false
  const loadingMore = allLoadingMore[key] ?? false
  // On a saved search column the board search narrows the column's own query.
  const searchActive = columnSearchActive(key, searchQuery, searchScope)
  const savedSearch = !!column.query
  const starredColumn = isUnifiedStarredColumn(column)
  // Every column pages on the single cursor now, unified included — the core
  // merges the per-account pages behind one. (The legacy per-account cursors
  // are still read from persisted boards, but nothing writes them.)
  const hasMore = starredColumn ? false : !!(allCursors[key] ?? '')
  const minimized = !!minimizedColumns[boardKey]
  const scrollerRef = useRef<HTMLDivElement | null>(null)
  useFillScroller(scrollerRef, {
    viewKey: `${key}:${filterMode}:${attachmentsOnly}:${searchActive ? searchQuery : ''}`,
    count: threads.length,
    canLoad: hasMore && !minimized,
    busy: loading || loadingMore,
    load: () => void loadMoreKanbanColumn(column),
  })
  const columnAccount =
    column.accountId !== 'unified' ? accounts.find((account) => account.id === column.accountId) : undefined
  const columnAccountLabel = columnAccount ? columnAccount.display_name || columnAccount.email || columnAccount.id : ''
  const isRss = isRssAccount(columnAccount, column.accountId)
  const isPaused = !!columnAccount?.paused
  // A feed account's column offers its folders once feeds are filed in any.
  const rssFolders =
    isRss &&
    (column.folderId.toLowerCase() !== 'inbox' ||
      labelFolders.some((folder) => folder.account_id === column.accountId && folder.role === 'folder'))
  const emptyText = columnEmptyText(
    filterMode,
    searchActive || savedSearch,
    rawThreads.length > 0,
    isRss,
    attachmentsOnly,
  )
  const [syncing, setSyncing] = useState(false)
  const [headerMenu, setHeaderMenu] = useState<{ x: number; y: number } | null>(null)
  const [editingQuery, setEditingQuery] = useState(false)
  // Only a per-account Trash/Junk column can be emptied — never a unified or
  // starred column, which span folders the action must not touch, nor a saved
  // search, which shows only some of its folder.
  const emptiableTarget =
    starredColumn || isRss || savedSearch || column.accountId === 'unified'
      ? null
      : emptiableFolder(
          labelFolders.find((folder) => folder.account_id === column.accountId && folder.id === column.folderId),
        )
  const columnFolder = labelFolders.find(
    (folder) => folder.account_id === column.accountId && folder.id === column.folderId,
  )
  // An ordinary folder of a single account can be deleted (or renamed) on the
  // server, as can a feed folder; the column follows it, so unified/starred
  // columns never offer this.
  const deletableTarget =
    starredColumn || savedSearch || column.accountId === 'unified'
      ? null
      : deletableFolder(
          columnFolder,
          labelFolders.filter((folder) => folder.account_id === column.accountId),
        )
  // A whole-folder export needs one real mailbox to list on the server. The
  // folder row only supplies a name: an inbox column is keyed "inbox" whatever
  // the server calls it, and the list may not have loaded yet.
  const canExportFolder = !starredColumn && !isRss && !savedSearch && !!columnAccount
  const exportColumnFolder = () => {
    const folder = labelFolders.find((item) => folderMatches(item, column.accountId, column.folderId))
    void exportFolderAsEml(column.accountId, column.folderId, folder?.name ?? column.folderId)
  }
  const deleteColumnFolder = () => {
    if (!deletableTarget) return
    void deleteFolder(column.accountId, column.folderId, deletableTarget.name, deletableTarget.nested)
  }
  // The column shows the new folder, as picking it in the column's folder
  // picker would.
  const canCreateFolder = !starredColumn && column.accountId !== 'unified' && !!columnAccount
  const newColumnFolder = async () => {
    const folder = await promptNewFolder(column.accountId)
    if (!folder || !switchKanbanColumnFolder(boardId, column, folder.id)) return
    void loadKanbanColumn({ ...column, folderId: folder.id }, true)
  }
  // Any folder that can be deleted can be renamed.
  const canRenameFolder =
    !starredColumn &&
    !savedSearch &&
    column.accountId !== 'unified' &&
    !!deletableFolder(
      columnFolder,
      labelFolders.filter((folder) => folder.account_id === column.accountId),
    )
  const renameColumnFolder = () => {
    if (!canRenameFolder || !columnFolder) return
    void renameFolder(column.accountId, columnFolder)
  }
  const emptyColumnFolder = async () => {
    if (!emptiableTarget) return
    if (!(await emptyFolder(column.accountId, column.folderId, emptiableTarget))) return
    setSyncing(true)
    try {
      await syncKanbanColumn(column)
    } finally {
      setSyncing(false)
    }
  }
  const desktopBulk = isWailsDesktopRuntime() || !!system
  const bulkItems = Object.values(bulkSelection)
  const bulkInColumn =
    desktopBulk && bulkItems.length > 0 && bulkItems.every((item) => item.groupKey === `kanban:${boardKey}`)

  const bulkItemFor = (thread: (typeof threads)[number]): BulkSelectionItem => {
    const starredFeed =
      starredColumn &&
      isRssAccount(
        accounts.find((acc) => acc.id === thread.account_id),
        thread.account_id,
      )
    const rowId = starredFeed ? thread.id : thread.thread_id
    return {
      key: `kanban:${boardKey}:${rowId}`,
      groupKey: `kanban:${boardKey}`,
      threadId: thread.thread_id,
      accountId: thread.account_id,
      folderId: thread.folder_id,
      surface: 'kanban',
      kind: isRss || starredFeed ? 'feed' : 'mail',
      unread: thread.unread,
      starred: thread.starred,
      draft: isDraftFolder(thread.folder_id, thread.account_id),
      trash: labelFolders.some(
        (folder) =>
          folder.account_id === thread.account_id && folder.id === thread.folder_id && folder.role === 'trash',
      ),
    }
  }

  const selectRangeTo = (target: BulkSelectionItem) => {
    const anchor = ui$.bulkAnchorKey.peek()
    const rows = threads.map(bulkItemFor)
    const targetIndex = rows.findIndex((item) => item.key === target.key)
    const anchorIndex = rows.findIndex((item) => item.key === anchor)
    if (targetIndex === -1 || anchorIndex === -1) {
      toggleBulkSelection(target)
      return
    }
    const [from, to] = targetIndex < anchorIndex ? [targetIndex, anchorIndex] : [anchorIndex, targetIndex]
    setBulkSelection(rows.slice(from, to + 1), target.key)
  }
  // Cards are memoized, so they get callbacks that keep their identity across
  // renders and read this render's helpers through a ref.
  const bulkHandlersRef = useRef({ bulkItemFor, selectRangeTo })
  bulkHandlersRef.current = { bulkItemFor, selectRangeTo }
  const onBulkRangeSelect = useCallback((thread: Message) => {
    const { bulkItemFor, selectRangeTo } = bulkHandlersRef.current
    selectRangeTo(bulkItemFor(thread))
  }, [])
  const onBulkModeSelect = useCallback((thread: Message) => {
    toggleBulkSelection(bulkHandlersRef.current.bulkItemFor(thread))
  }, [])
  const bulkBarRef = useRef<BulkActionBarHandle>(null)
  // Right-click acts on the selection; an unselected card joins it rather than
  // replacing cards the user picked one by one.
  const onBulkContextMenu = useCallback((thread: Message, event: ReactMouseEvent) => {
    const item = bulkHandlersRef.current.bulkItemFor(thread)
    if (!ui$.bulkSelection.peek()[item.key]) toggleBulkSelection(item)
    bulkBarRef.current?.openMenuAt(event.clientX, event.clientY)
  }, [])

  // The board's search effect doesn't watch the filters, so a filter change
  // reloads here with whatever search currently covers this column.
  useEffect(() => {
    void loadKanbanColumn(column, true, activeKanbanColumnQuery(column))
  }, [column.accountId, column.folderId, column.query, filterMode, attachmentsOnly])

  // The search moves into a column of its own. A search scoped to just this
  // column has done its job then, so it clears; a board-wide one stays.
  const saveSearch = () => {
    const saved = saveKanbanSearchColumn(boardId, column, searchQuery)
    if (!saved) return
    void loadKanbanColumn(saved, true)
    if (searchScope === key) kanban$.searchQuery.set('')
  }

  // The query is edited in the header, so a collapsed column opens first. An
  // edit that lands re-keys the column, which remounts it on its new query; an
  // empty, unchanged or duplicate one just puts the old query back.
  const startEditSearch = () => {
    settings$.kanbanMinimizedColumns[boardKey].set(false)
    setEditingQuery(true)
  }
  const commitEditSearch = (query: string) => {
    setEditingQuery(false)
    editKanbanSearchColumn(boardId, column, query)
  }

  const openHeaderMenu = (event: ReactMouseEvent<HTMLElement>) => {
    event.preventDefault()
    event.stopPropagation()
    setHeaderMenu({ x: event.clientX, y: event.clientY })
  }

  // Same actions whether the column is expanded or collapsed to a strip, so the
  // menu is built once and rendered next to either body.
  const headerContextMenu = headerMenu && (
    <FloatingContextMenu
      x={headerMenu.x}
      y={headerMenu.y}
      offset={4}
      onClose={() => setHeaderMenu(null)}
      overlay
      className="fixed z-50 min-w-[176px]"
      onContextMenu={(event) => {
        event.preventDefault()
        event.stopPropagation()
      }}
    >
      <ThreadActionsMenuItems
        filterMode={filterMode}
        onFilterChange={(mode) => {
          mail$.readThreads.set({})
          kanban$.filters[key].set(mode)
        }}
        attachmentsOnly={attachmentsOnly}
        onAttachmentsOnlyChange={(on) => kanban$.attachmentsOnly[key].set(on)}
        hasUnread={hasUnread}
        onMarkAllRead={() => void markColumnAllRead(column)}
        onEmptyFolder={emptiableTarget ? () => void emptyColumnFolder() : undefined}
        emptyFolderLabel={
          emptiableTarget?.role === 'junk' ? t('threads.actions.emptyJunk') : t('threads.actions.emptyTrash')
        }
        onDeleteFolder={deletableTarget ? deleteColumnFolder : undefined}
        onRenameFolder={canRenameFolder ? renameColumnFolder : undefined}
        onNewFolder={canCreateFolder ? () => void newColumnFolder() : undefined}
        onExportFolder={canExportFolder ? exportColumnFolder : undefined}
        onSync={async () => {
          setSyncing(true)
          try {
            await syncKanbanColumn(column)
          } finally {
            setSyncing(false)
          }
        }}
        syncing={syncing}
        syncLabel={isRss ? t('feeds.actions.syncFeeds') : undefined}
        syncingLabel={isRss ? t('feeds.actions.syncingFeeds') : undefined}
        moveItem={(close) => <MoveColumnItem boardId={boardId} column={column} close={close} />}
        onRemove={() => removeKanbanColumn(boardId, column)}
        onSearch={() => onSearchColumn(column)}
        searchLabel={t('kanban.actions.search', { defaultValue: 'Search' })}
        onSaveSearch={searchActive && !savedSearch ? saveSearch : undefined}
        onEditSearch={savedSearch ? startEditSearch : undefined}
        // A collapsed column shows no thread list, so filtering it has nothing to
        // act on until it expands.
        hideFilters={minimized}
        closeMenu={() => setHeaderMenu(null)}
      />
    </FloatingContextMenu>
  )

  if (minimized) {
    return (
      <>
        <KanbanColumnMinimized boardId={boardId} column={column} wrapper={wrapper} onContextMenu={openHeaderMenu} />
        {headerContextMenu}
      </>
    )
  }

  return (
    <section
      ref={wrapper.setNodeRef}
      style={{ width, ...wrapper.style }}
      title={wrapper.dropRejection}
      className={clsx(
        'relative flex h-full shrink-0 flex-col rounded-lg border transition-colors',
        columnSearchHighlightClass(searchActive, overWallpaper),
        // The column in the air is outlined the same way as one a card is over.
        columnDropTargetClass(wrapper.isOver || !!wrapper.isDragging, !!wrapper.dropRejection),
      )}
    >
      {wrapper.isOver && wrapper.dropRejection && (
        <div className="pointer-events-none absolute inset-x-3 top-1/2 z-20 -translate-y-1/2">
          <p className="rounded-xl border border-red-200 bg-red-50 p-3 text-center text-[0.6875rem] font-medium leading-relaxed text-red-600 shadow-sm dark:border-red-900/50 dark:bg-red-950/90 dark:text-red-400">
            {wrapper.dropRejection}
          </p>
        </div>
      )}
      {bulkInColumn ? (
        // Stands in for the header, so it has to carry the column's drag handle too.
        <div
          ref={wrapper.setHandleRef}
          className={wrapper.dragHandle ? 'shrink-0 cursor-grab touch-none active:cursor-grabbing' : 'shrink-0'}
          {...dragHandleProps(wrapper.dragHandle, true)}
        >
          <BulkActionBar
            ref={bulkBarRef}
            items={bulkItems}
            allItems={threads.map(bulkItemFor)}
            className="min-h-12 rounded-t-lg border-b border-border bg-transparent"
          />
        </div>
      ) : (
        <div
          ref={wrapper.setHandleRef}
          className={`flex h-12 shrink-0 items-center gap-2 border-b border-border px-3 ${
            wrapper.dragHandle ? 'cursor-grab touch-none active:cursor-grabbing' : ''
          }`}
          title={wrapper.dragHandle ? t('kanban.actions.dragToReorderColumn') : undefined}
          onClick={wrapper.scrollIntoView}
          onContextMenu={openHeaderMenu}
          {...dragHandleProps(wrapper.dragHandle)}
        >
          <div className="relative shrink-0">
            <AccountAvatar
              accountId={column.accountId}
              name={columnAccountLabel || accountLabel(column.accountId, accounts)}
              src={columnAccount?.avatar_url}
              size={26}
              fallback={isRss ? <Rss size={13} /> : undefined}
              className={isPaused ? 'grayscale opacity-40' : undefined}
            />
            {isPaused && (
              <span
                className="absolute -bottom-1 -right-1 flex h-3.5 w-3.5 items-center justify-center rounded-full bg-black/60 text-white/80 ring-2 ring-chats"
                title={t('settings.account.paused', { defaultValue: 'Paused' })}
              >
                <Pause size={7} className="fill-current" />
              </span>
            )}
            {/* A saved search marks its avatar too, so it stands apart from the folder's plain column. */}
            {!isPaused && column.query && (
              <span
                className="absolute -bottom-1 -right-1 flex h-3.5 w-3.5 items-center justify-center rounded-full bg-accent text-white ring-2 ring-chats"
                title={column.query}
              >
                <Search size={8} strokeWidth={3} />
              </span>
            )}
          </div>
          <div className="flex min-w-0 flex-1 items-center gap-2">
            <h3 className={clsx('flex min-w-0 text-xs font-bold', isPaused ? 'text-secondary' : 'text-primary')}>
              {isRss && !rssFolders ? (
                <span className="truncate">{folderLabel(column, labelFolders, accounts, t)}</span>
              ) : (
                <FolderSwitcher
                  accountId={column.accountId}
                  folderId={column.folderId}
                  // A unified column names itself ("Unified sent"): a board mixes
                  // it with single-account columns whose folders are called the
                  // same thing.
                  label={folderLabel(column, labelFolders, accounts, t)}
                  labelClassName="-mx-2"
                  // Folders already open as their own column on this board can't
                  // be switched to — the board would end up with duplicates. A
                  // saved search only collides with the same search elsewhere.
                  takenFolderIds={boardColumns
                    .filter(
                      (item) =>
                        item.accountId === column.accountId &&
                        item.folderId !== column.folderId &&
                        item.query === column.query,
                    )
                    .map((item) => item.folderId)}
                  onSelect={(nextFolderId) => {
                    if (!switchKanbanColumnFolder(boardId, column, nextFolderId)) return
                    void loadKanbanColumn({ ...column, folderId: nextFolderId }, true)
                  }}
                />
              )}
            </h3>
            {(((searchActive || savedSearch) && loading) || syncing) && (
              <Loader2 size={13} className="shrink-0 animate-spin text-accent" />
            )}
            {unreadCount > 0 && (
              <span className="h-4.5 min-w-4.5 px-1.5 flex items-center justify-center rounded-full bg-unread-bg text-unread-text text-[0.625rem] font-semibold leading-none shrink-0">
                {unreadCount}
              </span>
            )}
          </div>
          <div
            className="flex shrink-0 items-center gap-1"
            // Blank title stops the header's "Drag to reorder column" tooltip from
            // leaking onto the action buttons and the open dropdown menu.
            title=""
            onClick={(event) => event.stopPropagation()}
            onPointerDown={(event) => event.stopPropagation()}
            onContextMenu={(event) => event.stopPropagation()}
          >
            {isRss && (
              <IconButton
                icon={Plus}
                iconSize={15}
                label={t('feeds.actions.addToAccount')}
                size="sm"
                radius="lg"
                onClick={() => openAddFeed(column.accountId, column.folderId)}
              />
            )}
            <IconButton
              icon={Minus}
              iconSize={15}
              label={t('kanban.actions.minimize')}
              size="sm"
              radius="lg"
              onClick={() => settings$.kanbanMinimizedColumns[boardKey].set(true)}
            />
            <ThreadActionsMenu
              filterMode={filterMode}
              onFilterChange={(mode) => {
                mail$.readThreads.set({})
                kanban$.filters[key].set(mode)
              }}
              attachmentsOnly={attachmentsOnly}
              onAttachmentsOnlyChange={(on) => kanban$.attachmentsOnly[key].set(on)}
              hasUnread={hasUnread}
              onMarkAllRead={() => void markColumnAllRead(column)}
              onEmptyFolder={emptiableTarget ? () => void emptyColumnFolder() : undefined}
              emptyFolderLabel={
                emptiableTarget?.role === 'junk' ? t('threads.actions.emptyJunk') : t('threads.actions.emptyTrash')
              }
              onDeleteFolder={deletableTarget ? deleteColumnFolder : undefined}
              onRenameFolder={canRenameFolder ? renameColumnFolder : undefined}
              onNewFolder={canCreateFolder ? () => void newColumnFolder() : undefined}
              onExportFolder={canExportFolder ? exportColumnFolder : undefined}
              onSync={async () => {
                setSyncing(true)
                try {
                  await syncKanbanColumn(column)
                } finally {
                  setSyncing(false)
                }
              }}
              syncing={syncing}
              syncLabel={isRss ? t('feeds.actions.syncFeeds') : undefined}
              syncingLabel={isRss ? t('feeds.actions.syncingFeeds') : undefined}
              moveItem={(close) => <MoveColumnItem boardId={boardId} column={column} close={close} />}
              onRemove={() => removeKanbanColumn(boardId, column)}
              onSearch={() => onSearchColumn(column)}
              searchLabel={t('kanban.actions.search', { defaultValue: 'Search' })}
              onSaveSearch={searchActive && !savedSearch ? saveSearch : undefined}
              onEditSearch={savedSearch ? startEditSearch : undefined}
              size={14}
              triggerClassName="h-7 w-7"
            />
          </div>
        </div>
      )}
      {savedSearch && (
        // Its own row under the header: the query is what tells saved searches of
        // one folder apart, so it gets the column's width instead of squeezing
        // the folder name. Positioned for the editor's options form.
        <div className="relative flex shrink-0 px-3 pt-2 pb-1">
          <SavedSearchQuery
            query={column.query ?? ''}
            editing={editingQuery}
            onStartEdit={startEditSearch}
            onCommit={commitEditSearch}
            onCancel={() => setEditingQuery(false)}
          />
        </div>
      )}
      {headerContextMenu}
      <div
        ref={scrollerRef}
        data-thread-list
        data-kanban-column={boardKey}
        // Clipped to the column's inner corner, as rows run its full width.
        className="flex-1 overflow-y-auto rounded-b-[7px]"
        onScroll={(event) => {
          if (!hasMore || loadingMore) return
          const el = event.currentTarget
          if (el.scrollHeight - el.scrollTop - el.clientHeight < LOAD_MORE_THRESHOLD) {
            void loadMoreKanbanColumn(column)
          }
        }}
      >
        {threads.length === 0 ? (
          <div className="py-8 text-center text-xs font-medium text-secondary">
            {loading || syncing ? t('common.loading') : emptyText}
            {/* A narrowed page can come back empty with older mail still to
                read, and an empty column has nothing to scroll: offer the next
                page directly. */}
            {!loading && !syncing && hasMore && (
              <button
                className="mx-auto mt-3 flex h-8 items-center justify-center rounded-lg border border-border px-3 text-xs font-semibold text-secondary hover:bg-hover disabled:cursor-not-allowed disabled:opacity-60 cursor-pointer transition-colors"
                disabled={loadingMore}
                onClick={() => void loadMoreKanbanColumn(column)}
              >
                {loadingMore ? t('common.loading') : t('threads.actions.loadMore')}
              </button>
            )}
          </div>
        ) : (
          <>
            {threads.map((thread) => {
              const bulkItem = bulkItemFor(thread)
              return (
                <KanbanThreadCard
                  key={thread.id}
                  boardId={boardId}
                  thread={thread}
                  column={column}
                  menuOpen={threadMenu.isOpen(thread, boardKey)}
                  onOpenMenu={threadMenu.open}
                  ownerKey={boardKey}
                  bulkSelectable={desktopBulk && bulkInColumn}
                  bulkEnabled={desktopBulk}
                  bulkSelected={!!bulkSelection[bulkItem.key]}
                  onBulkRangeSelect={onBulkRangeSelect}
                  onBulkModeSelect={onBulkModeSelect}
                  onBulkPlainSelect={clearBulkSelection}
                  onBulkContextMenu={onBulkContextMenu}
                />
              )
            })}
            {loadingMore ? (
              <div className="py-3 text-center text-xs font-medium text-secondary">{t('common.loading')}</div>
            ) : (
              // A narrowed page can leave too few cards to scroll, so scrolling
              // alone can't always reach the rest.
              hasMore &&
              !loading && (
                <button
                  className="mx-auto my-2 flex h-8 items-center justify-center rounded-lg border border-border px-3 text-xs font-semibold text-secondary hover:bg-hover cursor-pointer transition-colors"
                  onClick={() => void loadMoreKanbanColumn(column)}
                >
                  {t('threads.actions.loadMore')}
                </button>
              )
            )}
          </>
        )}
      </div>
      {/* The controller is shared across columns; only render the menu for the
          column that opened it so it doesn't appear in every column at once. */}
      {threadMenu.menu?.ownerKey === boardKey && (
        <ThreadContextMenu
          controller={threadMenu}
          onSelectThread={(threadId) => {
            const thread = threads.find((item) => item.thread_id === threadId)
            if (thread) toggleBulkSelection(bulkItemFor(thread))
          }}
          onOpenThread={(threadId) => {
            const thread = threads.find((item) => item.thread_id === threadId)
            if (!thread) return
            // Leave paneThreadId on the card conversation behind the tabs (see
            // KanbanThreadCard's openInNewTab).
            // The tab keeps its card's column; Current keeps its own, unless
            // conversation tabs are off and the card went to Current.
            setKanbanPaneCard(openThreadTab(thread), thread.thread_id, boardKey)
          }}
          onAfterAction={(action, _threadId, detail) => {
            void refreshKanbanContextAction(column, action, detail, searchActive ? searchQuery : '')
          }}
          // Single-account columns move optimistically (and revert on failure) via
          // the shared mover. Unified columns fall back to the default move path,
          // which resolves the thread's real account.
          onMove={
            column.accountId === 'unified'
              ? undefined
              : (threadId, targetAccountId, targetFolderId) =>
                  onMoveThread(threadId, column, { accountId: targetAccountId, folderId: targetFolderId })
          }
        />
      )}
    </section>
  )
}

// A saved search column's query beside its folder name, edited in place. It sits
// inside the header's drag handle, so presses and keys in it stay its own: Enter
// or Space would otherwise pick the column up.
function SavedSearchQuery({
  query,
  editing,
  onStartEdit,
  onCommit,
  onCancel,
}: {
  query: string
  editing: boolean
  onStartEdit: () => void
  onCommit: (query: string) => void
  onCancel: () => void
}) {
  const { t } = useTranslation()
  const [draft, setDraft] = useState(query)
  // Cancelled, or committed from the options form: leaving the editor then commits nothing.
  const settled = useRef(false)
  const editorRef = useRef<HTMLSpanElement | null>(null)
  const inputRef = useRef<HTMLInputElement | null>(null)
  useEffect(() => {
    if (!editing) return
    setDraft(query)
    settled.current = false
  }, [editing, query])
  const chipClass =
    'flex min-w-0 items-center gap-1 rounded-md bg-accent/10 px-1.5 py-0.5 text-[0.625rem] font-semibold text-accent'
  const keepEvent = (event: { stopPropagation: () => void }) => event.stopPropagation()

  if (editing) {
    return (
      // Not positioned, so the options form lays out against its row, as wide as
      // the column; it still sits inside the editor, so focus moving into it
      // doesn't count as leaving.
      <span
        ref={editorRef}
        className={clsx(chipClass, 'flex-1')}
        onPointerDown={keepEvent}
        onClick={keepEvent}
        onKeyDown={keepEvent}
        onBlur={(event) => {
          if (settled.current || editorRef.current?.contains(event.relatedTarget as Node | null)) return
          // A date's picker renders outside it.
          if (targetWithin(event.relatedTarget, `[${PICKER_POPUP_ATTRIBUTE}]`)) return
          onCommit(draft)
        }}
        title=""
      >
        <Search size={10} className="shrink-0" />
        <input
          ref={inputRef}
          autoFocus
          value={draft}
          aria-label={t('kanban.actions.editSearch')}
          onChange={(event) => setDraft(event.target.value)}
          onKeyDown={(event) => {
            event.stopPropagation()
            // Enter and Escape belong to an IME while it composes. WebKit reports
            // the keystroke that ends a composition as keyCode 229 instead.
            if (event.nativeEvent.isComposing || event.keyCode === 229) return
            if (event.key === 'Enter') event.currentTarget.blur()
            if (event.key === 'Escape') {
              settled.current = true
              onCancel()
            }
          }}
          className="min-w-0 flex-1 border-0 bg-transparent p-0 text-[0.625rem] font-semibold text-primary outline-none"
        />
        <SearchOptions
          query={draft}
          anchorRef={editorRef}
          onSearch={(next) => {
            settled.current = true
            onCommit(next)
          }}
          onDismiss={() => inputRef.current?.focus()}
          submitLabel={t('buttons.save')}
        />
      </span>
    )
  }
  return (
    <button
      type="button"
      className={clsx(chipClass, 'cursor-pointer hover:bg-accent/15')}
      title={query}
      aria-label={t('kanban.actions.editSearch')}
      onPointerDown={keepEvent}
      onClick={(event) => {
        event.stopPropagation()
        onStartEdit()
      }}
    >
      <Search size={10} className="shrink-0" />
      <span className="truncate">{query}</span>
    </button>
  )
}

// A board column: both a thread drop target and a sortable item so the header
// grip can drag it to a new slot.
export function SortableColumn({
  boardId,
  column,
  dropRejection,
  onMoveThread,
  onSearchColumn,
  threadMenu,
}: {
  boardId: string
  column: KanbanColumn
  dropRejection?: string
  onMoveThread: (threadId: string, source: KanbanColumn, target: KanbanColumn) => void
  onSearchColumn: (column: KanbanColumn) => void
  threadMenu: ThreadContextMenuController
}) {
  const key = kanbanBoardColumnKey(boardId, column)
  const { setNodeRef, setActivatorNodeRef, attributes, listeners, transform, transition, isDragging, isOver, active } =
    useSortable({
      id: key,
      data: { type: 'column', column },
    })
  const nodeRef = useRef<HTMLElement | null>(null)
  const setColumnNodeRef = useCallback(
    (node: HTMLElement | null) => {
      nodeRef.current = node
      setNodeRef(node)
    },
    [setNodeRef],
  )
  const scrollColumnIntoView = useCallback(() => {
    nodeRef.current?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  }, [])
  const style: CSSProperties = {
    transform: CSS.Translate.toString(transform),
    transition,
    opacity: isDragging ? 0.5 : undefined,
    zIndex: isDragging ? 30 : undefined,
  }
  const wrapper: ColumnWrapper = {
    setNodeRef: setColumnNodeRef,
    setHandleRef: setActivatorNodeRef,
    scrollIntoView: scrollColumnIntoView,
    // A column passing over during a reorder is not a drop into this one.
    isOver: isOver && active?.data.current?.type === 'thread',
    isDragging,
    dropRejection,
    style,
    dragHandle: { ...attributes, ...listeners },
  }
  if (isChatSource(column.accountId)) return <ChatColumn boardId={boardId} column={column} wrapper={wrapper} />
  return (
    <KanbanColumnContent
      boardId={boardId}
      column={column}
      wrapper={wrapper}
      onMoveThread={onMoveThread}
      onSearchColumn={onSearchColumn}
      threadMenu={threadMenu}
    />
  )
}
