import { mixChats } from '../../lib/chatSources'
import { chatOnScreen, openChatBeside } from '../../states/chatTabs'
import { chatKey, chats$, serviceOf, showArchivedChats, titleOf } from '../../states/chats'
import { viewChatsOf } from '../../states/customViews'
import { ChatRow } from '../chats/ChatsList'
import { serviceName, useChatLabels } from '../chats/labels'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { CSSProperties, DragEvent, PointerEventHandler } from 'react'
import { Plus, SquarePen, MoreHorizontal, Loader2 } from 'lucide-react'
import { ChatsButton } from '../chats/ChatsButton'
import { ScheduledMailButton } from '../scheduled/ScheduledMail'
import { useValue } from '@legendapp/state/react'
import { useTranslation } from '../../lib/i18n'
import { openAddFeed, RSS_FEED_DRAG_TYPE } from '../../states/feeds'
import {
  keepThread,
  openComposeTab,
  openThreadTab,
  openMessageTab,
  openDraftConversationOrCompose,
  showPickedThread,
} from '../../states/compose'
import { accounts$, isLocalAccountId, isSendableAccount, mailboxesAddable } from '../../states/accounts'
import {
  clearBulkSelection,
  isWailsDesktopRuntime,
  selectedBulkItems,
  setBulkSelection,
  toggleBulkSelection,
  ui$,
  type BulkSelectionItem,
} from '../../states/ui'
import { connectivity$ } from '../../states/connectivity'
import { thread$ } from '../../states/thread'
import {
  mail$,
  getFilteredThreads,
  syncMail,
  loadMoreThreads,
  loadThreads,
  threadListViewKey,
  listFilterKey,
} from '../../states/mail'
import { isPeopleAccount, isSavedSearchAccount } from '../../states/customViews'
import { people$, unreadPeopleOnly } from '../../states/people'
import { settings$ } from '../../states/settings'
import { PeopleRows } from '../people/PeopleRows'
import { CustomViewDialog } from '../sidenav/CustomViewDialog'
import { markAllRead } from '../../states/mailFlags'
import {
  isDraftFolder,
  folderUnread,
  emptiableFolder,
  emptyFolder,
  deletableFolder,
  deleteFolder,
  promptNewFolder,
  renameFolder,
  setFolderNotify,
  isNotifiableFolder,
  folderMatches,
} from '../../states/mailFolders'
import { exportFolderAsEml } from '../../states/emlExport'
import { isRssAccount } from '../../lib/threadActions'
import { isThreadListDeleteKey, isTyping } from '../../lib/shortcuts'
import { accountLabel, folderLabel, foreignFolderLabel, useFoldersByAccount } from '../../lib/kanbanData'
import { isUnifiedStarred } from '../../lib/unifiedFolders'
import { isMergedAccount, isViewAccount, viewAccountId, type CustomView } from '../../lib/customViews'
import { AccountAvatar } from '../avatar/AccountAvatar'
import { EmptyState } from '../empty-state/EmptyState'
import { IconButton } from '../button/IconButton'
import { QuickSettingsMenu } from '../sidenav/QuickSettingsMenu'
import { useTitleBar } from '../titlebar/TitleBar'
import { LOAD_MORE_THRESHOLD, useFillScroller } from '../../lib/useFillScroller'
import { FolderSwitcher } from '../menu/FolderSwitcher'
import { ThreadActionsMenu } from './ThreadActionsMenu'
import { ThreadContextMenu, useThreadContextMenu } from './ThreadContextMenu'
import { ThreadListRow, type ThreadRowActions } from './ThreadListRow'
import { ThreadSearchInput } from './ThreadSearchInput'
import { BulkActionBar, type BulkActionBarHandle } from './BulkActionBar'

type ThreadListProps = {
  width?: number
  onResizeStart?: PointerEventHandler<HTMLDivElement>
}

/**
 * Width rule for the folder picker in the list header. With the search box in
 * the header the name is capped so a deep folder name can't crowd it out. With
 * the search in the title bar only a spacer shares the row, so the name takes
 * the room it needs and is cut off only when the row runs out; a fixed share
 * cut off short names ("Unified inbox") with a larger Text size.
 */
export function threadListFolderLabelClass(searchInTitleBar: boolean, hasAvatar = false): string {
  const base = '-ml-2 text-xs font-bold'
  if (searchInTitleBar) return `${base} min-w-0`
  // The avatar, its margin, and the additional flex gap take up 32px.
  const widthCap = hasAvatar ? 'max-w-[calc(40%+32px)]' : 'max-w-[40%]'
  return `${base} ${widthCap} shrink-0`
}

export function ThreadList({ width, onResizeStart }: ThreadListProps = {}) {
  const { t } = useTranslation()
  const query = useValue(ui$.query)
  const searchScope = useValue(ui$.searchScope)
  const busy = useValue(ui$.busy)
  const mobilePane = useValue(ui$.mobilePane)
  const selectedAccount = useValue(ui$.selectedAccount)
  const selectedFolder = useValue(ui$.selectedFolder)
  const selectedThread = useValue(ui$.selectedThread)
  const bulkSelection = useValue(ui$.bulkSelection)
  const accounts = useValue(accounts$)
  const folders = useValue(mail$.folders)
  const foldersByAccount = useFoldersByAccount()
  const system = useValue(ui$.system)
  const addable = useValue(mailboxesAddable)
  const filteredThreads = useValue(getFilteredThreads)
  const filterMode = useValue(ui$.filterMode)
  const attachmentsOnly = useValue(ui$.attachmentsOnly)
  const threadsCursor = useValue(mail$.threadsCursor)
  const threadsLoadingMore = useValue(mail$.threadsLoadingMore)
  // The rows on hand belong to the view they were loaded for. Until that is the
  // view being rendered, an empty list is a pending one, not an empty folder —
  // true from the first paint of a navigation, which is a frame or more before
  // the effect that starts the load.
  const threadsLoadedKey = useValue(mail$.threadsLoadedKey)
  // Nothing can be read while the core upgrades its store or is started again.
  const coreBusy = useValue(() => connectivity$.migrating.get() || connectivity$.coreDown.get())
  const threadsLoading =
    coreBusy ||
    threadsLoadedKey !==
      threadListViewKey(selectedAccount, selectedFolder, query, listFilterKey(filterMode, attachmentsOnly), searchScope)
  const threadMenu = useThreadContextMenu(accounts)
  // Starred is a folder of the unified view whose rows span every account. It
  // lists ordinary threads, so it shares this list's selection, context menu and
  // bulk selection; only the cross-account chrome below differs.
  const isStarredView = isUnifiedStarred(selectedAccount, selectedFolder)
  // Quick-settings (view + theme) anchor for the narrow-window header button.
  // The side navigation that normally hosts these controls is hidden at this width.
  const [quickMenu, setQuickMenu] = useState<{ x: number; y: number } | null>(null)
  const titleBar = useTitleBar()
  const [searchFocused, setSearchFocused] = useState(false)
  // Without a title bar of ours the search box is in this header, and searching
  // takes it over: the folder name and the icon buttons step aside so the box is
  // full width while it is being used. It stays open with text in it after blur,
  // so a typed query is never truncated out of view.
  const searchExpanded = !titleBar && (searchFocused || query.length > 0)

  // Keep the selected thread visible when it changes — chiefly so j/k keyboard
  // navigation can walk past the fold. `block: "nearest"` leaves already-visible
  // rows (e.g. mouse clicks) untouched.
  const selectedItemRef = useRef<HTMLDivElement | null>(null)
  const restoreFocusAfterDeleteRef = useRef(false)
  useEffect(() => {
    const selectedItem = selectedItemRef.current
    selectedItem?.scrollIntoView({ block: 'nearest' })
    if (restoreFocusAfterDeleteRef.current) {
      restoreFocusAfterDeleteRef.current = false
      selectedItem?.querySelector('button')?.focus()
    }
  }, [selectedThread])

  const archiveFolder = folders.find((f) => f.role === 'archive' || f.id === 'archive')
  const hasArchive = !!archiveFolder
  const archiveFolderId = archiveFolder?.id ?? 'archive'
  const inArchive = hasArchive && selectedFolder === archiveFolderId

  const activeAccount = accounts.find((acc) => acc.id === selectedAccount)
  const headerAccount = selectedAccount === 'unified' ? undefined : activeAccount
  const isRSSAccount = activeAccount?.provider === 'rss' || activeAccount?.auth_type === 'rss'
  const hasSendableAccount = accounts.some(isSendableAccount)
  // Non-null only in a per-account Trash/Junk folder, which is where the
  // destructive "empty" action is offered.
  const emptiableTarget =
    isStarredView || isRSSAccount || selectedAccount === 'unified'
      ? null
      : emptiableFolder(folders.find((folder) => folder.id === selectedFolder))
  // Any single mail or feed account (or local folders) can gain a folder.
  const canCreateFolder = !isStarredView && selectedAccount !== 'unified' && !!activeAccount
  // Opens the new folder, unless the view moved on while a slow server made
  // it: its id means nothing in another account, and the user went elsewhere.
  const createAndOpenFolder = async () => {
    const accountId = selectedAccount
    const folderId = selectedFolder
    const folder = await promptNewFolder(accountId)
    if (!folder || ui$.selectedAccount.peek() !== accountId || ui$.selectedFolder.peek() !== folderId) return
    ui$.selectedFolder.set(folder.id)
  }
  const selectedFolderRow = folders.find((folder) => folder.id === selectedFolder)
  // Non-null only in an ordinary folder of a single account, the only kind the
  // server lets us delete. The same rule gates renaming it. A feed folder is
  // one too: deleting it leaves its feeds in no folder.
  const deletableTarget =
    isStarredView || selectedAccount === 'unified' ? null : deletableFolder(selectedFolderRow, folders)
  // A whole-folder export needs one real mailbox to list on the server. The
  // folder row only supplies a name: the inbox is selected as "inbox" whatever
  // the server calls it, and the list may not have loaded yet.
  const notifyTarget =
    isStarredView || isRSSAccount || selectedAccount === 'unified'
      ? undefined
      : folders.find((folder) => folder.id === selectedFolder && isNotifiableFolder(folder))
  const canExportFolder = !isStarredView && !isRSSAccount && !!activeAccount && !!selectedFolder
  const exportFolderName =
    folders.find((folder) => folderMatches(folder, selectedAccount, selectedFolder))?.name ?? selectedFolder
  const hasUnread = isRSSAccount
    ? filteredThreads.some((thread) => thread.unread)
    : folderUnread(folders, selectedFolder) > 0 || filteredThreads.some((thread) => thread.unread)
  // A search pages on the cursor the core mints for it, whatever the filter chip
  // says — a query is answered by a search, not by a filtered listing. Without a
  // cursor (feeds, starred) there is nothing more to load. The attachments
  // toggle narrows the same cursor-paged listing, so it does not stop paging.
  // A saved search view is a search, typed into or not.
  const savedSearch = useValue(() => isSavedSearchAccount(ui$.selectedAccount.get()))
  const viewChats = useValue(() => viewChatsOf(ui$.selectedAccount.get()))
  const listsPeople = useValue(() => isPeopleAccount(ui$.selectedAccount.get()))
  const peopleUnreadOnly = useValue(unreadPeopleOnly)
  const peopleUnread = useValue(() => people$.unread[ui$.selectedAccount.get()].get() ?? 0)
  const view = useValue(() =>
    settings$.customViews.get().find((candidate) => viewAccountId(candidate.id) === ui$.selectedAccount.get()),
  )
  const [editingView, setEditingView] = useState<CustomView | null>(null)
  const openChatKey = useValue(chatOnScreen)
  const canLoadMore = !!threadsCursor && (!!query.trim() || savedSearch || filterMode === 'all')
  const scrollerRef = useRef<HTMLDivElement | null>(null)
  useFillScroller(scrollerRef, {
    viewKey: threadListViewKey(
      selectedAccount,
      selectedFolder,
      query,
      listFilterKey(filterMode, attachmentsOnly),
      searchScope,
    ),
    count: filteredThreads.length,
    canLoad: canLoadMore,
    busy: threadsLoading || threadsLoadingMore,
    load: () => void loadMoreThreads(),
  })
  const feedRowsDraggable = !isStarredView && isRSSAccount
  // The folder switcher needs a folder list to offer. That is an account's real
  // folders, or — in the unified view — the synthetic per-role list, where each
  // entry means "every account's own Sent/Archive/…". An RSS account's "inbox"
  // is the whole feed set, so it is offered only once feeds are filed in
  // folders.
  const showFolderSwitcher =
    !!selectedFolder &&
    (selectedAccount === 'unified' || !!activeAccount) &&
    (!isRSSAccount || folders.length > 1 || selectedFolder !== 'inbox')
  // Empty-state copy, which the folder switcher made it possible to land on for
  // any folder: "your inbox is empty" only holds in the inbox, and neither
  // wording holds while a search or filter is hiding the threads that are there.
  const inboxFolder = folders.find((folder) => folder.role === 'inbox' || folder.id === 'inbox')
  // Local folders have no Inbox and nothing to pull from a server.
  const inLocalFolders = isLocalAccountId(selectedAccount)
  const inInbox = !inLocalFolders && selectedFolder === (inboxFolder?.id ?? 'inbox')
  const narrowed = !!query.trim() || filterMode !== 'all' || attachmentsOnly
  const emptyStateTitle = narrowed
    ? t('empty.noMatchingMail')
    : isRSSAccount
      ? t('empty.noFeeds')
      : inInbox
        ? t('empty.noChats')
        : t('empty.nothingHereYet')
  const emptyStateText = narrowed
    ? t('empty.adjustSearchFilter')
    : isRSSAccount
      ? t('empty.addFeedToStart')
      : inArchive
        ? t('empty.noArchivedThreads')
        : inInbox
          ? t('empty.inboxEmpty')
          : inLocalFolders
            ? t('settings.sections.noLocalFolders')
            : t('empty.pullLatestMessages')
  const chatLabel = useChatLabels()
  const words = query.trim().toLowerCase()
  const shownChats = viewChats.filter(
    (chat) =>
      (listsPeople || !attachmentsOnly) &&
      ((listsPeople ? !peopleUnreadOnly : filterMode === 'all') ||
        // The open one stays, though it is read by now.
        (filterMode === 'unread' && (chat.unread > 0 || chat.invited || chatKey(chat) === openChatKey))) &&
      titleOf(chatLabel, chat).toLowerCase().includes(words),
  )
  const rows = mixChats(filteredThreads, shownChats, canLoadMore)
  // The list may have been left at the archived ones.
  const archivedChats = useValue(chats$.archived)
  useEffect(() => {
    if (archivedChats && isViewAccount(selectedAccount)) showArchivedChats(false)
  }, [archivedChats, selectedAccount])
  const loadMoreButton = (
    <button
      className="mx-3 my-3 flex h-9 shrink-0 items-center justify-center rounded-lg border border-border text-xs font-semibold text-secondary hover:bg-hover disabled:cursor-not-allowed disabled:opacity-60 cursor-pointer transition-colors"
      disabled={threadsLoadingMore}
      onClick={() => void loadMoreThreads()}
    >
      {threadsLoadingMore ? t('common.loading') : t('threads.actions.loadMore')}
    </button>
  )
  const desktopBulk = isWailsDesktopRuntime() || !!system
  const bulkItems = selectedBulkItems()
  const bulkGroupKey = `thread-list:${selectedAccount}:${selectedFolder}`
  const bulkBarRef = useRef<BulkActionBarHandle>(null)
  const bulkInThisList =
    desktopBulk && bulkItems.length > 0 && bulkItems.every((item) => item.groupKey === bulkGroupKey)

  const bulkItemFor = (thread: (typeof filteredThreads)[number]): BulkSelectionItem => {
    // Cross-account lists (unified, starred) mix mail and feed rows, so the kind
    // comes from the row's own account rather than the selected one.
    const rowIsFeed =
      isRSSAccount ||
      isRssAccount(
        accounts.find((acc) => acc.id === thread.account_id),
        thread.account_id,
      )
    return {
      key: `thread-list:${isStarredView && rowIsFeed ? thread.id : thread.thread_id}`,
      groupKey: bulkGroupKey,
      threadId: thread.thread_id,
      accountId: thread.account_id,
      folderId: thread.folder_id,
      surface: 'thread-list',
      kind: rowIsFeed ? 'feed' : 'mail',
      unread: thread.unread,
      starred: thread.starred,
      draft: isDraftFolder(thread.folder_id, thread.account_id),
      trash: folders.some((folder) => folder.id === thread.folder_id && folder.role === 'trash'),
    }
  }

  // Ctrl/Cmd+click and double-click. Starred feed rows are single articles, so
  // they open in a reader tab, as their plain click does.
  const openInNewTab = (thread: (typeof filteredThreads)[number]) => {
    if (
      isStarredView &&
      isRssAccount(
        accounts.find((acc) => acc.id === thread.account_id),
        thread.account_id,
      )
    ) {
      openMessageTab(thread)
      ui$.mobilePane.set('conversation')
      return
    }
    openThreadTab(thread)
  }

  const selectRangeTo = (target: BulkSelectionItem) => {
    const anchor = ui$.bulkAnchorKey.peek()
    const rows = filteredThreads.map(bulkItemFor)
    const targetIndex = rows.findIndex((item) => item.key === target.key)
    const anchorIndex = rows.findIndex((item) => item.key === anchor)
    if (targetIndex === -1 || anchorIndex === -1) {
      toggleBulkSelection(target)
      return
    }
    const [from, to] = targetIndex < anchorIndex ? [targetIndex, anchorIndex] : [anchorIndex, targetIndex]
    setBulkSelection(rows.slice(from, to + 1), target.key)
  }

  const startFeedDrag = (event: DragEvent<HTMLDivElement>, thread: (typeof filteredThreads)[number]) => {
    if (!feedRowsDraggable) return
    event.dataTransfer.effectAllowed = 'move'
    event.dataTransfer.setData(
      RSS_FEED_DRAG_TYPE,
      JSON.stringify({ threadId: thread.thread_id, accountId: thread.account_id }),
    )
    event.dataTransfer.setData('text/plain', thread.subject || thread.from_name || t('feeds.fallbackName'))
  }

  const rowHandlers: ThreadRowActions = {
    startDrag: (thread, event) => startFeedDrag(event, thread),
    select: (thread, event) => {
      if (!bulkInThisList && (event.metaKey || event.ctrlKey)) {
        openInNewTab(thread)
        return
      }
      if (desktopBulk && event.shiftKey) {
        selectRangeTo(bulkItemFor(thread))
        return
      }
      if (bulkInThisList) {
        toggleBulkSelection(bulkItemFor(thread))
        return
      }
      clearBulkSelection()
      if (isDraftFolder(thread.folder_id, thread.account_id)) {
        ui$.selectedThread.set(thread.thread_id)
        ui$.mobilePane.set('conversation')
        void openDraftConversationOrCompose(thread)
        return
      }
      if (isStarredView) {
        // RSS rows carry their full body: open the item directly in
        // a reader tab. Mail rows are ordinary threads.
        const account = accounts.find((acc) => acc.id === thread.account_id)
        if (isRssAccount(account, thread.account_id)) {
          openMessageTab(thread)
          ui$.mobilePane.set('conversation')
          return
        }
      }
      showPickedThread(thread.thread_id)
    },
    keep: (thread) => {
      // A draft's first click already resumed it in the composer.
      if (bulkInThisList || isDraftFolder(thread.folder_id, thread.account_id)) return
      const account = accounts.find((acc) => acc.id === thread.account_id)
      // A starred feed item's first click opened its reader tab.
      if (isStarredView && isRssAccount(account, thread.account_id)) return
      keepThread(thread)
    },
    openMenu: (thread, event) => {
      if (bulkInThisList) {
        event.preventDefault()
        event.stopPropagation()
        // Right-click acts on the selection; an unselected row joins it
        // rather than replacing rows the user picked one by one.
        const bulkItem = bulkItemFor(thread)
        if (!bulkItems.some((item) => item.key === bulkItem.key)) toggleBulkSelection(bulkItem)
        bulkBarRef.current?.openMenuAt(event.clientX, event.clientY)
        return
      }
      threadMenu.open(event, thread)
    },
  }
  // The rows keep one set of actions, which run the handlers drawn last.
  const latestHandlers = useRef(rowHandlers)
  useLayoutEffect(() => {
    latestHandlers.current = rowHandlers
  })
  const [rowActions] = useState<ThreadRowActions>(() => ({
    startDrag: (...args) => latestHandlers.current.startDrag(...args),
    select: (...args) => latestHandlers.current.select(...args),
    keep: (...args) => latestHandlers.current.keep(...args),
    openMenu: (...args) => latestHandlers.current.openMenu(...args),
  }))
  const today = new Date().toDateString()

  return (
    <section
      data-thread-list
      className={`relative flex w-full shrink-0 flex-col bg-chats min-[769px]:w-[var(--thread-list-width)] min-[769px]:border-r min-[769px]:border-border/60 ${
        mobilePane === 'threads' ? 'max-[768px]:flex' : 'max-[768px]:hidden'
      }`}
      onKeyDownCapture={(event) => {
        // Not from the list's search field: Backspace there edits the query,
        // and the next selection change must not pull focus out of it.
        if (isThreadListDeleteKey(event.key) && !isTyping(event.target)) restoreFocusAfterDeleteRef.current = true
      }}
      style={width ? ({ '--thread-list-width': `${width}px` } as CSSProperties) : undefined}
    >
      {/* The edge shadow KanbanConversationPane casts onto the board, drawn
      here rather than as the message pane's box-shadow: WebKitGTK paints the
      scrolling list over a later sibling's shadow. */}
      <div className="pointer-events-none absolute inset-y-0 right-0 z-20 hidden w-1.5 bg-linear-to-l from-black/[0.045] to-transparent min-[769px]:block" />
      {onResizeStart && (
        <div
          className="absolute right-0 top-0 z-30 hidden h-full w-2 translate-x-1 cursor-col-resize min-[769px]:block"
          onPointerDown={onResizeStart}
          title={t('layout.resizeThreadList')}
        >
          <div className="mx-auto h-full w-px bg-transparent hover:bg-accent" />
        </div>
      )}
      {bulkInThisList ? (
        <BulkActionBar
          ref={bulkBarRef}
          items={bulkItems}
          allItems={filteredThreads.map(bulkItemFor)}
          className="min-h-12"
        />
      ) : (
        // Less padding on the right than the left: the trailing icon buttons carry
        // their own, so px-4 on both sides left the row lopsided.
        <div className="flex h-12 shrink-0 flex-row items-center gap-3 pl-4 pr-2 border-b border-border/60">
          <div className="flex items-center gap-2 w-full">
            {/* Current folder, doubling as a picker: switching here retargets the
              list the same way it retargets a kanban column. */}
            {showFolderSwitcher && !searchExpanded && (
              <FolderSwitcher
                accountId={selectedAccount}
                folderId={selectedFolder}
                label={folderLabel({ accountId: selectedAccount, folderId: selectedFolder }, folders, accounts, t)}
                leading={
                  headerAccount && (
                    <AccountAvatar
                      key={headerAccount.id}
                      accountId={headerAccount.id}
                      name={accountLabel(headerAccount.id, accounts)}
                      src={headerAccount.avatar_url}
                      size={24}
                      className="mr-1"
                    />
                  )
                }
                labelClassName={threadListFolderLabelClass(titleBar, !!headerAccount)}
                onSelect={(nextFolderId) => ui$.selectedFolder.set(nextFolderId)}
              />
            )}
            {isViewAccount(selectedAccount) && !searchExpanded && (
              <span className="min-w-0 truncate px-2 text-sm font-semibold text-primary">{folders[0]?.name}</span>
            )}
            {titleBar ? <div className="flex-1" /> : <ThreadSearchInput onFocusChange={setSearchFocused} />}

            {!searchExpanded && (
              <>
                {/* Add account: only reachable here when the side navigation is hidden (narrow). */}
                {addable && (
                  <IconButton
                    icon={Plus}
                    iconSize={18}
                    label={t('accounts.actions.addAccount')}
                    size="md"
                    radius="lg"
                    className="min-[769px]:hidden"
                    onClick={() => ui$.setupOpen.set(true)}
                  />
                )}
                {/* Compose remains in the header when the side navigation is hidden. */}
                <ChatsButton className="min-[769px]:hidden" />
                <ScheduledMailButton className="min-[769px]:hidden" />
                {hasSendableAccount && !isStarredView && !isRSSAccount && (
                  <IconButton
                    icon={SquarePen}
                    iconSize={16}
                    label={t('composer.actions.newMessage')}
                    className="min-[769px]:hidden"
                    size="md"
                    radius="lg"
                    onClick={() => openComposeTab()}
                  />
                )}
                {isRSSAccount && (
                  <IconButton
                    icon={Plus}
                    iconSize={16}
                    label={t('feeds.actions.addToAccount')}
                    size="md"
                    radius="lg"
                    onClick={() => openAddFeed(selectedAccount, selectedFolder)}
                  />
                )}
                {/* Filter + mark-all-read overflow menu (shared with kanban columns).
                Hidden in the starred view, where the list is starred-only by definition. */}
                {!isStarredView && (
                  <ThreadActionsMenu
                    filterMode={listsPeople ? (peopleUnreadOnly ? 'unread' : 'all') : filterMode}
                    onFilterChange={(mode) => ui$.filterMode.set(mode)}
                    hideStarred={listsPeople}
                    attachmentsOnly={!listsPeople && attachmentsOnly}
                    onAttachmentsOnlyChange={listsPeople ? undefined : (on) => ui$.attachmentsOnly.set(on)}
                    hasUnread={listsPeople ? peopleUnread > 0 || viewChats.some((chat) => chat.unread > 0) : hasUnread}
                    onMarkAllRead={() => markAllRead()}
                    onEmptyFolder={
                      emptiableTarget
                        ? () =>
                            void emptyFolder(selectedAccount, selectedFolder, emptiableTarget).then(async (emptied) => {
                              if (emptied) await loadThreads(false)
                            })
                        : undefined
                    }
                    emptyFolderLabel={
                      emptiableTarget?.role === 'junk'
                        ? t('threads.actions.emptyJunk')
                        : t('threads.actions.emptyTrash')
                    }
                    onDeleteFolder={
                      deletableTarget
                        ? () =>
                            void deleteFolder(
                              selectedAccount,
                              selectedFolder,
                              deletableTarget.name,
                              deletableTarget.nested,
                            )
                        : undefined
                    }
                    onNewFolder={canCreateFolder ? () => void createAndOpenFolder() : undefined}
                    onRenameFolder={
                      selectedFolderRow && !isStarredView && !!deletableFolder(selectedFolderRow, folders)
                        ? () => void renameFolder(selectedAccount, selectedFolderRow)
                        : undefined
                    }
                    onToggleNotify={
                      notifyTarget
                        ? () =>
                            void setFolderNotify(
                              selectedAccount,
                              notifyTarget.id,
                              !notifyTarget.notify,
                              notifyTarget.name,
                            )
                        : undefined
                    }
                    notifyEnabled={!!notifyTarget?.notify}
                    onExportFolder={
                      canExportFolder
                        ? () => void exportFolderAsEml(selectedAccount, selectedFolder, exportFolderName)
                        : undefined
                    }
                    onSync={syncMail}
                    onEditView={view ? () => setEditingView(view) : undefined}
                    syncing={busy}
                    allLabel={isRSSAccount ? t('filters.allFeeds') : t('filters.all')}
                    syncLabel={isRSSAccount ? t('feeds.actions.syncFeeds') : t('threads.actions.syncMailbox')}
                    syncingLabel={isRSSAccount ? t('feeds.actions.syncingFeeds') : t('threads.actions.syncing')}
                  />
                )}
                {/* View + theme: only reachable here when the side navigation is hidden
                  (narrow) and there is no title bar of ours holding it. */}
                {!titleBar && (
                  <IconButton
                    icon={MoreHorizontal}
                    iconSize={18}
                    label={t('sidenav.actions.viewAndTheme')}
                    size="md"
                    radius="lg"
                    className="min-[769px]:hidden"
                    onClick={(e) => {
                      const rect = e.currentTarget.getBoundingClientRect()
                      setQuickMenu({ x: rect.right - 208, y: rect.bottom })
                    }}
                  />
                )}
              </>
            )}
          </div>
        </div>
      )}

      {quickMenu && (
        <QuickSettingsMenu
          anchor={{ x: quickMenu.x, y: quickMenu.y, placement: 'down' }}
          onClose={() => setQuickMenu(null)}
        />
      )}

      {editingView && <CustomViewDialog view={editingView} onClose={() => setEditingView(null)} />}

      {/* Thread List Items */}
      <div
        ref={scrollerRef}
        className="flex flex-1 flex-col overflow-y-auto"
        onScroll={(event) => {
          if (!canLoadMore || threadsLoadingMore) return
          const el = event.currentTarget
          if (el.scrollHeight - el.scrollTop - el.clientHeight < LOAD_MORE_THRESHOLD) {
            void loadMoreThreads()
          }
        }}
      >
        {accounts.length === 0 && !coreBusy ? (
          <EmptyState title={t('empty.welcomeTitle')} text={t('empty.mailSetupText')} />
        ) : listsPeople ? (
          <PeopleRows chats={shownChats} openChatKey={openChatKey} />
        ) : rows.length === 0 ? (
          // An empty list mid-load is "not here yet", not "nothing here": telling
          // the user their folder is empty and then filling it a moment later is
          // the wrong answer twice. Spin until the load lands, same as the
          // conversation pane does while a thread is being fetched.
          threadsLoading ? (
            <div className="flex h-full items-center justify-center" role="status" aria-label={t('common.loading')}>
              <Loader2 size={28} className="animate-spin text-secondary/70" />
            </div>
          ) : isStarredView ? (
            <EmptyState title={t('empty.noStarredItems')} text={t('empty.noStarredItemsText')} />
          ) : (
            // A narrowed page can come back empty with older mail still to read
            // (the core stops reading on after a few emptied pages), so an empty
            // list is not the end while the cursor says otherwise.
            <EmptyState
              title={emptyStateTitle}
              text={emptyStateText}
              action={canLoadMore ? loadMoreButton : undefined}
            />
          )
        ) : (
          <>
            {rows.map((row) => {
              if (!('thread_id' in row))
                return (
                  <div key={chatKey(row)} className="border-b border-border/40">
                    <ChatRow
                      chat={row}
                      active={chatKey(row) === openChatKey}
                      service={serviceName(serviceOf(row.account_id))}
                      onOpen={openChatBeside}
                    />
                  </div>
                )
              const thread = row
              return (
                <ThreadListRow
                  key={thread.id}
                  thread={thread}
                  actions={rowActions}
                  selectedRef={selectedItemRef}
                  active={thread.thread_id === selectedThread}
                  badgeAccount={
                    isStarredView || isMergedAccount(selectedAccount)
                      ? accounts.find((acc) => acc.id === thread.account_id)
                      : undefined
                  }
                  folderLabel={foreignFolderLabel(
                    thread,
                    selectedAccount,
                    selectedFolder,
                    folders,
                    foldersByAccount,
                    accounts,
                    t,
                  )}
                  menuOpen={threadMenu.isOpen(thread)}
                  draggable={feedRowsDraggable && !thread.all_feeds}
                  bulkSelectable={desktopBulk && bulkInThisList}
                  bulkSelected={!!bulkSelection[bulkItemFor(thread).key]}
                  today={today}
                />
              )
            })}
            {canLoadMore && loadMoreButton}
          </>
        )}
      </div>

      <ThreadContextMenu
        controller={threadMenu}
        onSelectThread={(threadId) => {
          const thread = filteredThreads.find((item) => item.thread_id === threadId)
          if (thread) toggleBulkSelection(bulkItemFor(thread))
        }}
        onOpenThread={(threadId) => {
          const thread = filteredThreads.find((item) => item.thread_id === threadId)
          if (thread) openThreadTab(thread)
        }}
      />
    </section>
  )
}
