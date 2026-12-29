import { useRef, useState } from 'react'
import { MenuSurface } from '../menu/MenuSurface'
import type { ReactNode } from 'react'
import {
  MoreHorizontal,
  Inbox,
  Mail,
  Bell,
  BellOff,
  BookmarkPlus,
  Pencil,
  Star,
  Paperclip,
  Check,
  CheckCheck,
  Download,
  EyeOff,
  FolderPen,
  FolderPlus,
  FolderX,
  RefreshCw,
  Search,
  Settings2,
  Trash2,
} from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import type { FilterMode } from '../../states/ui'
import { targetWithin, useDismissOnOutside } from '../menu/useDismissOnOutside'
import { MenuItem } from '../menu/MenuItem'
import { menuItemBase } from '../menu/menuStyles'

export type ThreadActionsMenuItemsProps = {
  filterMode: FilterMode
  onFilterChange: (mode: FilterMode) => void
  /** The attachments toggle, independent of `filterMode`; hidden unless wired. */
  attachmentsOnly?: boolean
  onAttachmentsOnlyChange?: (on: boolean) => void
  hasUnread: boolean
  onMarkAllRead: () => void
  /** Only wired for a per-account Trash or Junk folder; the item is hidden otherwise. */
  onEmptyFolder?: () => void
  emptyFolderLabel?: string
  /** Only wired for an ordinary folder of a single mail account; hidden otherwise. */
  onDeleteFolder?: () => void
  /** Only wired for an ordinary folder of a single mail account; hidden otherwise. */
  onRenameFolder?: () => void
  /** Only wired for a single mail account (or local folders); hidden otherwise. */
  onNewFolder?: () => void
  /** Only wired for a folder of a single mail account; hidden otherwise. */
  onExportFolder?: () => void
  /** Only wired for a non-inbox folder of a single mail account; hidden otherwise. */
  onToggleNotify?: () => void
  notifyEnabled?: boolean
  onSync?: () => void
  syncing?: boolean
  syncLabel?: string
  syncingLabel?: string
  allLabel?: string
  /** A kanban column's row to move it to another board. */
  moveItem?: (close: () => void) => ReactNode
  onRemove?: () => void
  onSearch?: () => void
  searchLabel?: string
  /** Only wired while a search is showing in a kanban column; hidden otherwise. */
  onSaveSearch?: () => void
  /** Only wired for a saved search kanban column; hidden otherwise. */
  onEditSearch?: () => void
  /** Only wired for a smart folder; hidden otherwise. */
  onEditView?: () => void
  /** Set where the list can't be narrowed to starred items. */
  hideStarred?: boolean
  /** Set where the filtered list isn't on screen (a collapsed kanban column). */
  hideFilters?: boolean
  closeMenu: () => void
}

export function ThreadActionsMenuItems({
  filterMode,
  onFilterChange,
  attachmentsOnly = false,
  onAttachmentsOnlyChange,
  hasUnread,
  onMarkAllRead,
  onEmptyFolder,
  emptyFolderLabel,
  onDeleteFolder,
  onRenameFolder,
  onNewFolder,
  onExportFolder,
  onToggleNotify,
  notifyEnabled = false,
  onSync,
  syncing = false,
  syncLabel,
  syncingLabel,
  allLabel,
  moveItem,
  onRemove,
  onSearch,
  searchLabel,
  onSaveSearch,
  onEditSearch,
  onEditView,
  hideStarred = false,
  hideFilters = false,
  closeMenu,
}: ThreadActionsMenuItemsProps) {
  const { t } = useTranslation()

  const filterItem = (mode: FilterMode, label: string, icon: ReactNode) => (
    <button
      className={`${menuItemBase} flex-nowrap ${
        filterMode === mode ? 'bg-accent/10 dark:bg-accent/15 text-accent' : 'text-primary hover:bg-hover'
      }`}
      onClick={() => {
        onFilterChange(mode)
        closeMenu()
      }}
    >
      {icon}
      <span className="whitespace-nowrap shrink-0">{label}</span>
    </button>
  )

  return (
    <>
      {!hideFilters && (
        <>
          {filterItem('all', allLabel ?? t('filters.all'), <Inbox size={13} className="text-secondary shrink-0" />)}
          {filterItem('unread', t('filters.unread'), <Mail size={13} className="text-secondary shrink-0" />)}
          {!hideStarred &&
            filterItem('starred', t('filters.starred'), <Star size={13} className="text-secondary shrink-0" />)}
          {onAttachmentsOnlyChange && (
            <>
              {/* An on/off narrowing on top of the choice above, not a fourth
                  choice: unread mail with attachments is a view of its own. */}
              <div className="my-1 border-t border-border" />
              <button
                role="menuitemcheckbox"
                aria-checked={attachmentsOnly}
                className={`${menuItemBase} flex-nowrap ${
                  attachmentsOnly ? 'bg-accent/10 dark:bg-accent/15 text-accent' : 'text-primary hover:bg-hover'
                }`}
                onClick={() => {
                  onAttachmentsOnlyChange(!attachmentsOnly)
                  closeMenu()
                }}
              >
                <Paperclip size={13} className="text-secondary shrink-0" />
                <span className="whitespace-nowrap shrink-0">{t('filters.hasAttachment')}</span>
                <Check size={13} className={`ml-auto shrink-0 ${attachmentsOnly ? '' : 'invisible'}`} />
              </button>
            </>
          )}
          <div className="my-1 border-t border-border" />
        </>
      )}
      <MenuItem
        className="flex-nowrap disabled:cursor-not-allowed disabled:opacity-50"
        disabled={!hasUnread}
        icon={<CheckCheck size={13} className="text-secondary shrink-0" />}
        label={<span className="whitespace-nowrap shrink-0">{t('threads.actions.markAllAsRead')}</span>}
        onClick={() => {
          onMarkAllRead()
          closeMenu()
        }}
      />
      {onEmptyFolder && (
        <MenuItem
          className="flex-nowrap text-rose-600 dark:text-rose-400"
          icon={<Trash2 size={13} className="shrink-0" />}
          label={
            <span className="whitespace-nowrap shrink-0">{emptyFolderLabel ?? t('threads.actions.emptyTrash')}</span>
          }
          onClick={() => {
            onEmptyFolder()
            closeMenu()
          }}
        />
      )}
      {onSearch && (
        <MenuItem
          className="flex-nowrap"
          icon={<Search size={13} className="text-secondary shrink-0" />}
          label={
            <span className="whitespace-nowrap shrink-0">
              {searchLabel ?? t('kanban.actions.search', { defaultValue: 'Search' })}
            </span>
          }
          onClick={() => {
            onSearch()
            closeMenu()
          }}
        />
      )}
      {onSaveSearch && (
        <MenuItem
          className="flex-nowrap"
          icon={<BookmarkPlus size={13} className="text-secondary shrink-0" />}
          label={<span className="whitespace-nowrap shrink-0">{t('kanban.actions.saveSearchAsColumn')}</span>}
          onClick={() => {
            onSaveSearch()
            closeMenu()
          }}
        />
      )}
      {onEditSearch && (
        <MenuItem
          className="flex-nowrap"
          icon={<Pencil size={13} className="text-secondary shrink-0" />}
          label={<span className="whitespace-nowrap shrink-0">{t('kanban.actions.editSearch')}</span>}
          onClick={() => {
            onEditSearch()
            closeMenu()
          }}
        />
      )}
      {(onSync || onToggleNotify || onExportFolder || onRemove) && (
        <>
          <div className="my-1 border-t border-border" />
          {onSync && (
            <MenuItem
              className="flex-nowrap"
              icon={
                <RefreshCw
                  size={13}
                  className={`text-secondary shrink-0 ${syncing ? 'animate-spin text-accent' : ''}`}
                />
              }
              label={
                <span className="whitespace-nowrap shrink-0">
                  {syncing
                    ? (syncingLabel ?? t('threads.actions.syncing'))
                    : (syncLabel ?? t('threads.actions.syncMailbox'))}
                </span>
              }
              onClick={() => {
                onSync()
                closeMenu()
              }}
            />
          )}
          {onToggleNotify && (
            <MenuItem
              className="flex-nowrap"
              icon={
                notifyEnabled ? (
                  <BellOff size={13} className="text-secondary shrink-0" />
                ) : (
                  <Bell size={13} className="text-secondary shrink-0" />
                )
              }
              label={
                <span className="whitespace-nowrap shrink-0">
                  {notifyEnabled ? t('folders.notify.disable') : t('folders.notify.enable')}
                </span>
              }
              onClick={() => {
                onToggleNotify()
                closeMenu()
              }}
            />
          )}
          {onExportFolder && (
            <MenuItem
              className="flex-nowrap"
              icon={<Download size={13} className="text-secondary shrink-0" />}
              label={<span className="whitespace-nowrap shrink-0">{t('folders.exportEml')}</span>}
              onClick={() => {
                onExportFolder()
                closeMenu()
              }}
            />
          )}
          {moveItem?.(closeMenu)}
          {onRemove && (
            <MenuItem
              className="flex-nowrap"
              icon={<EyeOff size={13} className="text-secondary shrink-0" />}
              label={<span className="whitespace-nowrap shrink-0">{t('kanban.actions.hideColumn')}</span>}
              onClick={() => {
                onRemove()
                closeMenu()
              }}
            />
          )}
        </>
      )}
      {/* Changes to the folder itself, the one destructive item last. */}
      {(onNewFolder || onRenameFolder || onDeleteFolder) && (
        <>
          <div className="my-1 border-t border-border" />
          {onNewFolder && (
            <MenuItem
              className="flex-nowrap"
              icon={<FolderPlus size={13} className="text-secondary shrink-0" />}
              label={<span className="whitespace-nowrap shrink-0">{t('folders.newFolderOrLabel')}</span>}
              onClick={() => {
                onNewFolder()
                closeMenu()
              }}
            />
          )}
          {onRenameFolder && (
            <MenuItem
              className="flex-nowrap"
              icon={<FolderPen size={13} className="text-secondary shrink-0" />}
              label={<span className="whitespace-nowrap shrink-0">{t('folders.rename.action')}</span>}
              onClick={() => {
                onRenameFolder()
                closeMenu()
              }}
            />
          )}
          {onDeleteFolder && (
            <MenuItem
              className="flex-nowrap text-rose-600 dark:text-rose-400"
              icon={<FolderX size={13} className="shrink-0" />}
              label={<span className="whitespace-nowrap shrink-0">{t('folders.delete.action')}</span>}
              onClick={() => {
                onDeleteFolder()
                closeMenu()
              }}
            />
          )}
        </>
      )}
      {onEditView && (
        <>
          <div className="my-1 border-t border-border" />
          <MenuItem
            className="flex-nowrap"
            icon={<Settings2 size={13} className="text-secondary shrink-0" />}
            label={<span className="whitespace-nowrap shrink-0">{t('views.edit')}</span>}
            onClick={() => {
              onEditView()
              closeMenu()
            }}
          />
        </>
      )}
    </>
  )
}

// Shared overflow menu for a list of threads: filter (all / unread / starred)
// plus mark-all-as-read. Used by the chat thread list header and each kanban
// column header. Purely presentational; the host wires state and actions.
export function ThreadActionsMenu({
  filterMode,
  onFilterChange,
  attachmentsOnly = false,
  onAttachmentsOnlyChange,
  hasUnread,
  onMarkAllRead,
  onEmptyFolder,
  emptyFolderLabel,
  onDeleteFolder,
  onRenameFolder,
  onNewFolder,
  onExportFolder,
  onToggleNotify,
  notifyEnabled = false,
  onSync,
  syncing = false,
  syncLabel,
  syncingLabel,
  allLabel,
  moveItem,
  onRemove,
  onSearch,
  searchLabel,
  onSaveSearch,
  onEditSearch,
  onEditView,
  hideStarred,
  size = 16,
  triggerClassName = 'h-8 w-8',
}: {
  filterMode: FilterMode
  onFilterChange: (mode: FilterMode) => void
  attachmentsOnly?: boolean
  onAttachmentsOnlyChange?: (on: boolean) => void
  hasUnread: boolean
  onMarkAllRead: () => void
  onEmptyFolder?: () => void
  emptyFolderLabel?: string
  onDeleteFolder?: () => void
  onRenameFolder?: () => void
  onNewFolder?: () => void
  onExportFolder?: () => void
  onToggleNotify?: () => void
  notifyEnabled?: boolean
  onSync?: () => void
  syncing?: boolean
  syncLabel?: string
  syncingLabel?: string
  allLabel?: string
  /** A kanban column's row to move it to another board. */
  moveItem?: (close: () => void) => ReactNode
  onRemove?: () => void
  onSearch?: () => void
  searchLabel?: string
  /** Only wired while a search is showing in a kanban column; hidden otherwise. */
  onSaveSearch?: () => void
  /** Only wired for a saved search kanban column; hidden otherwise. */
  onEditSearch?: () => void
  /** Only wired for a smart folder; hidden otherwise. */
  onEditView?: () => void
  /** Set where the list can't be narrowed to starred items. */
  hideStarred?: boolean
  size?: number
  triggerClassName?: string
}) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const rootRef = useRef<HTMLDivElement | null>(null)

  useDismissOnOutside(
    open,
    // A row's flyout is portalled out of the menu.
    (target) =>
      Boolean(rootRef.current?.contains(target as Node)) || targetWithin(target, '[data-thread-context-menu]'),
    () => setOpen(false),
  )

  const filterActive = filterMode !== 'all' || attachmentsOnly

  return (
    <div ref={rootRef} className="relative">
      <button
        className={`flex ${triggerClassName} shrink-0 items-center justify-center rounded-lg cursor-pointer transition-all ${
          filterActive ? 'bg-accent text-accent-label shadow-sm shadow-accent/20' : 'hover:bg-hover text-secondary'
        }`}
        onClick={(event) => {
          event.stopPropagation()
          setOpen((value) => !value)
        }}
        title={t('threads.actions.title')}
      >
        <MoreHorizontal size={size} />
      </button>
      {open && (
        <MenuSurface
          className="absolute right-0 mt-1.5 z-50 min-w-[160px] w-max select-none"
          onClick={(event) => event.stopPropagation()}
        >
          <ThreadActionsMenuItems
            filterMode={filterMode}
            onFilterChange={onFilterChange}
            attachmentsOnly={attachmentsOnly}
            onAttachmentsOnlyChange={onAttachmentsOnlyChange}
            hasUnread={hasUnread}
            onMarkAllRead={onMarkAllRead}
            onEmptyFolder={onEmptyFolder}
            emptyFolderLabel={emptyFolderLabel}
            onDeleteFolder={onDeleteFolder}
            onRenameFolder={onRenameFolder}
            onNewFolder={onNewFolder}
            onExportFolder={onExportFolder}
            onToggleNotify={onToggleNotify}
            notifyEnabled={notifyEnabled}
            onSync={onSync}
            syncing={syncing}
            syncLabel={syncLabel}
            syncingLabel={syncingLabel}
            allLabel={allLabel}
            moveItem={moveItem}
            onRemove={onRemove}
            onSearch={onSearch}
            searchLabel={searchLabel}
            onSaveSearch={onSaveSearch}
            onEditSearch={onEditSearch}
            onEditView={onEditView}
            hideStarred={hideStarred}
            closeMenu={() => setOpen(false)}
          />
        </MenuSurface>
      )}
    </div>
  )
}
