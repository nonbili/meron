import { useEffect, useMemo, useState, type ReactNode } from 'react'
import {
  closestCenter,
  DndContext,
  DragOverlay,
  KeyboardSensor,
  PointerSensor,
  useSensor,
  useSensors,
} from '@dnd-kit/core'
import { SortableContext, horizontalListSortingStrategy, sortableKeyboardCoordinates } from '@dnd-kit/sortable'
import { Columns3, Plus, SquarePen } from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { useTranslation } from '../../lib/i18n'
import { invoke } from '../../lib/bridge'
import { accounts$, isSendableAccount } from '../../states/accounts'
import { clearBulkSelection, focusGlobalSearch, ui$ } from '../../states/ui'
import { mail$ } from '../../states/mail'
import { ensureAccountFolders, publishCachedFolders, refreshAccountFoldersCache } from '../../states/mailFolders'
import { openComposeTab } from '../../states/compose'
import type { Folder } from '../../types'
import {
  addKanbanColumn,
  getKanbanColumns,
  kanbanBoardColumnKey,
  kanbanColumnKey,
  kanban$,
  removeKanbanColumn,
  setGlobalKanbanFilter,
  setGlobalKanbanAttachmentsOnly,
  type KanbanColumn,
} from '../../states/kanban'
import { settings$ } from '../../states/settings'
import { EmptyState } from '../empty-state/EmptyState'
import { IconButton } from '../button/IconButton'
import { useChatSourceGroups } from '../chats/useChatSourceGroups'
import { AddColumnDialog, type AccountGroup } from './AddColumnDialog'
import { SortableColumn } from './KanbanBoardColumn'
import { KanbanDragPreview } from './KanbanThreadCard'
import { useThreadContextMenu } from '../threads/ThreadContextMenu'
import { useTitleBar } from '../titlebar/TitleBar'
import { expandSearchScope, KanbanSearch } from './KanbanSearch'
import { BoardMenu, FilterSwitch } from './KanbanBoardMenu'
import {
  isRSSAccount,
  loadKanbanColumn,
  resolveKanbanMove,
  restrictColumnDragToHorizontal,
  useFoldersByAccount,
} from '../../lib/kanbanData'
import { boardWallpaper, wallpaperCss } from '../../lib/wallpapers'
import { useKanbanBoardSync, useKanbanDnd } from './useKanbanBoard'

// Module constants, not inline objects: useSensor memoizes on the options'
// identity, and fresh sensors on every board render change dnd-kit's context,
// which re-renders every card on the board (each is a useDraggable consumer)
// on any click or right-click.
const POINTER_SENSOR_OPTIONS = { activationConstraint: { distance: 6 } }
const KEYBOARD_SENSOR_OPTIONS = { coordinateGetter: sortableKeyboardCoordinates }

/**
 * `aside`: the board's conversation pane (App builds it). It opens beside the
 * columns, *under* the board's header, so the header stays a toolbar across
 * the whole board and its filters don't move when a card is opened.
 */
export function KanbanView({ boardId, aside }: { boardId: string; aside?: ReactNode }) {
  const { t } = useTranslation()
  const accounts = useValue(accounts$)
  const foldersByAccount = useFoldersByAccount()
  const boards = useValue(settings$.kanbanBoards)
  const lockScroll = useValue(settings$.kanbanLockScroll)
  const chatGroups = useChatSourceGroups()
  const globalFilter = useValue(kanban$.globalFilter)
  const attachmentsOnly = useValue(kanban$.globalAttachmentsOnly)
  const searchQuery = useValue(kanban$.searchQuery)
  const searchScope = useValue(kanban$.searchScope)
  const titleBar = useTitleBar()
  const board = boards.find((item) => item.id === boardId)
  // No layer at all when unset, so the default board keeps the plain theme surface.
  const wallpaper = boardWallpaper(board?.wallpaper)
  const boardWallpaperCss = wallpaper ? wallpaperCss(wallpaper) : null
  const [dialogOpen, setDialogOpen] = useState(false)
  const hasSendableAccount = accounts.some(isSendableAccount)
  const visibleColumns = useMemo(() => getKanbanColumns(boardId), [boards, boardId])
  // The keyboard sensor is for column headers only; cards drop its listener.
  const sensors = useSensors(
    useSensor(PointerSensor, POINTER_SENSOR_OPTIONS),
    useSensor(KeyboardSensor, KEYBOARD_SENSOR_OPTIONS),
  )
  // The dialog picks folders; saved searches are not among its options, so they
  // stay out of what it can add or remove.
  const selectedKeys = useMemo(
    () => visibleColumns.filter((column) => !column.query).map((column) => kanbanColumnKey(column)),
    [visibleColumns],
  )
  // Derived from the folder cache rather than snapshotted when the dialog opens,
  // so a folder LIST that finishes while it is open shows up without reopening.
  const dialogGroups = useMemo<AccountGroup[]>(
    () => [
      ...accounts.map((account) => ({
        accountId: account.id,
        label: account.display_name || account.email || account.id,
        avatarUrl: account.avatar_url,
        isRSS: isRSSAccount(account.id, accounts),
        folders: foldersByAccount[account.id] ?? [],
      })),
      ...chatGroups,
    ],
    [accounts, foldersByAccount, chatGroups],
  )

  useKanbanBoardSync(boardId, visibleColumns, accounts)
  const { dragPreview, copyDrag, cancelDrag, moveThread, handleDragStart, handleDragEnd } = useKanbanDnd(
    boardId,
    accounts,
  )
  // One controller for the whole board so a right-click in one column closes any
  // menu open in another (only one thread menu can be open at a time).
  const threadMenu = useThreadContextMenu(accounts)
  // Only a thread drag sets a preview (a column reorder clears it), so this is
  // empty while columns are being rearranged.
  const dropRejections = useMemo<Record<string, string>>(() => {
    if (!dragPreview) return {}
    const rejections: Record<string, string> = {}
    for (const column of visibleColumns) {
      // Several cards are turned away only when none of them would go anywhere:
      // the drop moves the ones that can and reports the rest.
      const resolutions = dragPreview.threads.map((thread) =>
        resolveKanbanMove(dragPreview.column, column, thread, accounts, copyDrag),
      )
      const blocked = resolutions.find((resolution) => resolution.kind === 'blocked')
      const idle = (kind: string) => kind === 'blocked' || kind === 'noop'
      if (blocked?.kind === 'blocked' && resolutions.every((resolution) => idle(resolution.kind))) {
        rejections[kanbanColumnKey(column)] = t(blocked.reasonKey)
      }
    }
    return rejections
  }, [accounts, copyDrag, dragPreview, t, visibleColumns])

  useEffect(() => {
    clearBulkSelection()
  }, [boardId])

  useEffect(() => {
    clearBulkSelection()
  }, [globalFilter, attachmentsOnly, searchQuery, searchScope])

  function openDialog() {
    // Kick a real folder LIST per account and open immediately on the cache. The
    // sync is async and deduped in core; its mail.synced({folders:true}) refreshes
    // foldersByAccount, and because the groups below are derived from that cache
    // the open dialog repaints with folders added on the server since last sync.
    for (const account of accounts) {
      void ensureAccountFolders(account.id, {
        forceRefresh: !isRSSAccount(account.id, accounts),
        waitForRefresh: true,
      })
    }
    setDialogOpen(true)
  }

  function searchColumn(column: KanbanColumn) {
    kanban$.searchScope.set(kanbanColumnKey(column))
    expandSearchScope(boardId, kanbanColumnKey(column))
    focusGlobalSearch()
  }

  // Saved searches keep their query in the key, past the folder.
  function columnFromKey(key: string): KanbanColumn | null {
    const [accountId, folderId, ...query] = key.split('\n')
    if (!accountId || !folderId) return null
    return query.length ? { accountId, folderId, query: query.join('\n') } : { accountId, folderId }
  }

  function applyColumns(nextKeys: string[]) {
    const next = new Set(nextKeys)
    const current = new Set(selectedKeys)

    for (const key of nextKeys) {
      if (current.has(key)) continue
      const column = columnFromKey(key)
      if (!column) continue
      kanban$.threads[key].set([])
      kanban$.loading[key].set(true)
      addKanbanColumn(boardId, column)
      void loadKanbanColumn(column, true)
    }

    for (const key of selectedKeys) {
      if (next.has(key)) continue
      const column = columnFromKey(key)
      if (column) removeKanbanColumn(boardId, column)
    }

    setDialogOpen(false)
  }

  async function createDialogFolder(accountId: string, name: string): Promise<Folder> {
    const result = await invoke<{ folders: Folder[] }>('mail.folderCreate', { account_id: accountId, name })
    const folder = result.folders?.[0]
    if (!folder) throw new Error(t('folders.createdMissing'))
    // A feed account's list leads with its Inbox, whatever it is named: read
    // it again from the core rather than sort the new folder in by name.
    if (isRSSAccount(accountId, accounts)) {
      await refreshAccountFoldersCache(accountId, false)
      publishCachedFolders(accountId)
      return folder
    }

    const mergeFolders = (items: Folder[]) => {
      const byId = new Map(items.map((item) => [item.id, item]))
      byId.set(folder.id, folder)
      return [...byId.values()].sort((a, b) => a.name.localeCompare(b.name))
    }

    const nextFolders = mergeFolders(mail$.foldersByAccount[accountId].peek() ?? [])
    mail$.foldersByAccount[accountId].set(nextFolders)
    if (ui$.selectedAccount.peek() === accountId) {
      mail$.folders.set(mergeFolders(mail$.folders.peek() ?? []))
    }
    return folder
  }

  if (accounts.length === 0) {
    return (
      <section className="flex flex-1 bg-raised dark:bg-chats">
        <EmptyState title={t('empty.welcomeTitle')} text={t('empty.kanbanSetupText')} />
      </section>
    )
  }

  return (
    <section className="flex flex-1 min-w-0 flex-col bg-raised dark:bg-chats max-[768px]:w-full">
      <div
        // No backdrop blur: the header sits in the content frame's rounded
        // top-left corner, and WebKit (WebKitGTK, WKWebView) can fail to clip a
        // blurred, separately composited layer to a rounded corner. Nothing
        // scrolls under the header, so the blur changed nothing visible there.
        // Above the conversation header (z-40), below title-bar dropdowns (z-50).
        className="@container relative z-[45] flex h-12 shrink-0 items-center gap-3 border-b border-border/50 bg-header/70 px-4"
      >
        <div className="flex min-w-0 flex-1 items-center gap-2.5">
          {board?.avatarUrl ? (
            <img
              src={board.avatarUrl}
              alt=""
              className="h-8 w-8 shrink-0 rounded-lg object-cover border border-accent/10"
            />
          ) : (
            <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-accent/10 text-accent shrink-0 border border-accent/10">
              <Columns3 size={16} />
            </div>
          )}
          <h2 className="truncate text-sm font-bold text-primary">{board?.name || t('kanban.board.defaultName')}</h2>
        </div>
        {/* In the title bar instead when Meron draws one. */}
        {!titleBar && <KanbanSearch boardId={boardId} />}
        <FilterSwitch value={globalFilter} onChange={setGlobalKanbanFilter} />
        {hasSendableAccount && (
          <IconButton
            icon={SquarePen}
            label={t('composer.actions.newMessage')}
            className="min-[769px]:hidden"
            onClick={() => {
              const id = openComposeTab()
              if (!id) return
              ui$.mobilePane.set('conversation')
            }}
          />
        )}
        <BoardMenu
          boardId={boardId}
          filterMode={globalFilter}
          onFilterChange={setGlobalKanbanFilter}
          attachmentsOnly={attachmentsOnly}
          onAttachmentsOnlyChange={setGlobalKanbanAttachmentsOnly}
          onAddColumn={openDialog}
        />
      </div>
      {dialogOpen && (
        <AddColumnDialog
          groups={dialogGroups}
          initialSelected={selectedKeys}
          // One unified entry, not one per unified folder: the column's own
          // header switches it to Starred/Sent/… once it is on the board, the
          // same way a single-account column is retargeted.
          specialOptions={[
            {
              key: kanbanColumnKey({ accountId: 'unified', folderId: 'inbox' }),
              label: t('kanban.columns.unifiedInbox'),
              icon: 'inbox',
            },
          ]}
          onClose={() => setDialogOpen(false)}
          onApply={applyColumns}
          onCreateFolder={createDialogFolder}
        />
      )}
      {/* The conversation pane slides over the board from this row's right edge
      (relative), and only within the row (overflow-hidden): with Tasks or the
      contacts or the calendar open beside the board it must not cover them.
      The row must never scroll (index.css, .kanban-row): the composer takes
      focus while its pane still waits off the edge, and the browser scrolls the
      row to reveal it, pushing the columns left. The slide then lands that far
      past its place, and all of it jumps back when the pane settles into the
      row. The handler covers older WebKit, which has no `overflow: clip`. */}
      <div
        className="kanban-row relative flex min-h-0 flex-1"
        onScroll={(event) => {
          if (event.target !== event.currentTarget) return
          event.currentTarget.scrollLeft = 0
          event.currentTarget.scrollTop = 0
        }}
      >
        <div className="flex min-w-0 flex-1 flex-col">
          <DndContext
            sensors={sensors}
            collisionDetection={closestCenter}
            modifiers={[restrictColumnDragToHorizontal]}
            // Locked boards stay put: a drag never scrolls the columns out from
            // under the pointer, so a curated set of visible columns keeps its
            // place. Off-screen columns are still reachable via "Move to…".
            autoScroll={!lockScroll}
            onDragStart={handleDragStart}
            onDragEnd={handleDragEnd}
            onDragCancel={cancelDrag}
          >
            <div className="relative flex flex-1 min-h-0">
              {boardWallpaperCss && (
                <div className={`absolute inset-0 ${boardWallpaperCss.className}`} style={boardWallpaperCss.style} />
              )}
              <div className="relative flex flex-1 min-h-0 gap-2 overflow-x-auto scroll-px-2 p-2">
                {visibleColumns.length === 0 ? (
                  <div className="flex flex-1 items-center justify-center">
                    <EmptyState title={t('empty.noColumns')} text={t('empty.noColumnsText')} />
                  </div>
                ) : (
                  <SortableContext
                    items={visibleColumns.map((column) => kanbanBoardColumnKey(boardId, column))}
                    strategy={horizontalListSortingStrategy}
                  >
                    {visibleColumns.map((column) => (
                      <SortableColumn
                        key={kanbanColumnKey(column)}
                        boardId={boardId}
                        column={column}
                        // While a card is in the air, every column that would refuse
                        // it says so up front instead of only after the drop.
                        dropRejection={dropRejections[kanbanColumnKey(column)]}
                        onMoveThread={moveThread}
                        onSearchColumn={searchColumn}
                        threadMenu={threadMenu}
                      />
                    ))}
                  </SortableContext>
                )}
                <button
                  type="button"
                  className="group flex h-full w-11 shrink-0 cursor-pointer items-center justify-center rounded-lg border border-dashed border-border/80 bg-chats/45 text-secondary backdrop-blur-sm transition-colors hover:border-accent/50 hover:bg-chats/75 hover:text-accent focus-visible:border-accent focus-visible:ring-2 focus-visible:ring-accent/30"
                  title={t('kanban.actions.addColumn')}
                  aria-label={t('kanban.actions.addColumn')}
                  onClick={() => void openDialog()}
                >
                  <span className="flex h-7 w-7 items-center justify-center rounded-full bg-chats/80 shadow-sm transition-colors group-hover:bg-accent/10">
                    <Plus size={16} />
                  </span>
                </button>
              </div>
            </div>
            <DragOverlay dropAnimation={null}>
              {dragPreview ? (
                <KanbanDragPreview
                  thread={dragPreview.thread}
                  column={dragPreview.column}
                  // Feeds have no copies: a Ctrl/Option drag of one still moves it.
                  copy={copyDrag && !isRSSAccount(dragPreview.thread.account_id, accounts)}
                  count={dragPreview.threads.length}
                />
              ) : null}
            </DragOverlay>
          </DndContext>
        </div>
        {aside}
      </div>
    </section>
  )
}
