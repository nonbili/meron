import { memo, useEffect, useRef, type MouseEvent as ReactMouseEvent } from 'react'
import { useDraggable } from '@dnd-kit/core'
import { CSS } from '@dnd-kit/utilities'
import { Plus } from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { useTranslation } from '../../lib/i18n'
import { accounts$ } from '../../states/accounts'
import { ui$ } from '../../states/ui'
import {
  keepThread,
  openMessageTab,
  openDraftConversationOrCompose,
  openThreadTab,
  showPickedThread,
} from '../../states/compose'
import { compose$ } from '../../states/composeState'
import { mail$ } from '../../states/mailState'
import { isDraftFolder } from '../../states/mailFolders'
import { thread$ } from '../../states/thread'
import {
  focusKanbanThreadFolder,
  kanbanBoardColumnKey,
  kanban$,
  setKanbanPaneCard,
  type KanbanColumn,
} from '../../states/kanban'
import { foreignFolderLabel, isUnifiedStarredColumn, useFoldersByAccount } from '../../lib/kanbanData'
import { isLinuxPlatform } from '../../lib/platform'
import { isRssAccount } from '../../lib/threadActions'
import { clsx } from '../../lib/utils'
import type { Message } from '../../types'
import { ThreadListItem } from '../threads/ThreadListItem'
import type { ThreadContextMenuController } from '../threads/ThreadContextMenu'
import { KANBAN_PANE_ANIMATION_MS } from './KanbanConversationPane'

// The longest the selected card is followed while the conversation pane opens.
const FOLLOW_CAP_MS = 2000

const userAgent = navigator.userAgent
// WebKit can leave a card's children blank after it scrolls into view (bug 321501).
const isWebKitGtk = isLinuxPlatform(userAgent) && /AppleWebKit\//.test(userAgent) && !/Chrom(?:e|ium)\//.test(userAgent)

// Memoized, and every store read below is narrowed to this card, so a click or
// right-click re-renders only the cards whose highlight actually changes rather
// than every card on the board (which grows as columns page in more mail).
export const KanbanThreadCard = memo(function KanbanThreadCard({
  boardId,
  thread,
  column,
  menuOpen,
  onOpenMenu,
  ownerKey,
  bulkSelectable = false,
  bulkEnabled = false,
  bulkSelected = false,
  onBulkRangeSelect,
  onBulkModeSelect,
  onBulkPlainSelect,
  onBulkContextMenu,
}: {
  boardId: string
  thread: Message
  column: KanbanColumn
  menuOpen: boolean
  onOpenMenu: ThreadContextMenuController['open']
  // Identifies this card's column so the shared menu only renders here.
  ownerKey: string
  bulkSelectable?: boolean
  bulkEnabled?: boolean
  bulkSelected?: boolean
  // Handed the card's thread, so the column can pass one stable callback to all.
  onBulkRangeSelect?: (thread: Message) => void
  onBulkModeSelect?: (thread: Message) => void
  onBulkPlainSelect?: () => void
  onBulkContextMenu?: (thread: Message, event: ReactMouseEvent) => void
}) {
  const { t } = useTranslation()
  const accounts = useValue(accounts$)
  const account = accounts.find((item) => item.id === thread.account_id)
  const folders = useValue(mail$.folders)
  const foldersByAccount = useFoldersByAccount()
  const moving = useValue(() => kanban$.movingThread.get() === thread.thread_id)
  // Carried along with the dragged card, as part of its column's selection.
  const carryingHere = useValue(() => kanban$.carrying.get() === ownerKey)
  const carried = bulkSelected && carryingHere
  const selectedItemRef = useRef<HTMLDivElement | null>(null)
  const starredColumn = isUnifiedStarredColumn(column)
  const starredFeed = starredColumn && isRssAccount(account, thread.account_id)
  const sourceFolderLabel = foreignFolderLabel(
    thread,
    column.accountId,
    column.folderId,
    folders,
    foldersByAccount,
    accounts,
    t,
  )
  // Scoped to the column: the same thread can sit in two columns of one board
  // (a unified inbox next to the account's own), and draggable ids must be unique.
  const draggableId = `${ownerKey}\n${starredFeed ? thread.id : thread.thread_id}`
  const { attributes, listeners, setNodeRef, transform, isDragging } = useDraggable({
    id: draggableId,
    // A unified column's cards are draggable too: the card carries the thread's
    // real account/folder, which the drop resolves as the move's origin.
    data: { type: 'thread', threadId: thread.thread_id, source: column, selected: bulkSelected },
    // An RSS account's "All" card is no feed to move.
    disabled: !!thread.all_feeds,
  })
  // The card selected from the keyboard (Esc, then the arrow keys) reads as
  // selected while nothing is on screen in the pane.
  const keyboardSelected = useValue(() => {
    const keyboardCard = kanban$.keyboardCard.get()
    return (
      !kanban$.paneThreadId.get() &&
      !compose$.activeTab.get() &&
      keyboardCard?.columnKey === kanbanBoardColumnKey(boardId, column) &&
      (starredFeed ? keyboardCard.itemId === thread.id : keyboardCard.threadId === thread.thread_id)
    )
  })
  // Highlight is keyed off the open pane, not ui$.selectedThread, so a card can
  // never read as "selected" while its conversation pane is closed: the thread
  // tab on screen, a card kept in a tab of its own, else the one in Current.
  const paneSelected = useValue(() => {
    const activeTab = compose$.activeTab.get()
    const tab = compose$.tabs.get().find((item) => item.id === activeTab)
    return (tab?.kind === 'thread' ? tab.threadId : kanban$.paneThreadId.get()) === thread.thread_id
  })
  // A starred feed item opens in its own reader tab rather than as the card
  // conversation, so it reads as selected while that tab is on screen. Its
  // thread_id is the whole feed's, so match the tab by the item's own id.
  const tabSelected = useValue(() => starredFeed && compose$.activeTab.get() === thread.id)
  const active = (starredFeed ? tabSelected : paneSelected) || keyboardSelected

  // Follow the card until the pane is in place: the board narrows only when
  // the pane has slid open (KanbanConversationPane drops data-pane-lifted),
  // and the slide waits for the pane's first paint (usePaneSlideIn), which a
  // slow machine can take a while over. A card that fits now can end up under
  // the pane. Capped, so a pane that never settles cannot pin the scroll.
  useEffect(() => {
    if (!active) return
    const keepInView = () => selectedItemRef.current?.scrollIntoView({ block: 'nearest' })
    keepInView()
    const start = performance.now()
    const settled = (now: number) =>
      now - start >= KANBAN_PANE_ANIMATION_MS && !document.querySelector('[data-pane-lifted]')
    let frame = requestAnimationFrame(function follow(now) {
      keepInView()
      if (!settled(now) && now - start < FOLLOW_CAP_MS) frame = requestAnimationFrame(follow)
    })
    return () => cancelAnimationFrame(frame)
  }, [active])

  // The selected card has the keyboard (Esc, the arrow keys), so Return opens it.
  useEffect(() => {
    if (!keyboardSelected) return
    const row = selectedItemRef.current?.querySelector<HTMLElement>('[data-thread-row]')
    if (row && document.activeElement !== row) row.focus()
  }, [keyboardSelected])

  // Ctrl/Cmd+click and double-click. Starred feed items are single articles and
  // open in a reader tab, as their plain click does. The pane shows for any
  // active tab, so paneThreadId stays the card conversation behind the tabs:
  // pointing it at the tab would leave an empty, unclosable Current behind.
  const openInNewTab = () => {
    if (starredFeed) {
      openMessageTab(thread)
      kanban$.paneColumnKey.set(kanbanBoardColumnKey(boardId, column))
    } else {
      // The tab keeps its card's column; Current keeps its own, unless
      // conversation tabs are off and the card went to Current.
      setKanbanPaneCard(openThreadTab(thread), thread.thread_id, kanbanBoardColumnKey(boardId, column))
    }
    ui$.mobilePane.set('conversation')
  }

  // Cards are dragged by pointer only: the board's keyboard sensor is for column
  // headers, and here it would swallow Enter/Space meant for the row.
  const { onKeyDown: _keyboardDrag, ...pointerListeners } = listeners ?? {}

  const style = {
    transform: transform && !isDragging ? CSS.Translate.toString(transform) : undefined,
    opacity: isDragging || carried ? 0.18 : moving ? 0.55 : undefined,
    zIndex: isDragging ? 20 : undefined,
  }

  return (
    <div
      ref={setNodeRef}
      style={style}
      {...attributes}
      {...pointerListeners}
      data-kanban-thread={thread.thread_id}
      data-kanban-item={starredFeed ? thread.id : undefined}
      onBlur={(event) => {
        // Focus moving on within the window ends the selection; the window
        // itself losing focus (another app) keeps it for when it comes back.
        if (!keyboardSelected || !document.hasFocus()) return
        if (event.currentTarget.contains(event.relatedTarget as Node | null)) return
        kanban$.keyboardCard.set(null)
      }}
    >
      <ThreadListItem
        thread={thread}
        contextMenuOpen={menuOpen}
        active={starredColumn ? active : paneSelected || keyboardSelected}
        rootRef={active ? selectedItemRef : undefined}
        badgeAccount={column.accountId === 'unified' ? account : undefined}
        folderLabel={sourceFolderLabel}
        // Rows run the column's full width, split by faint dividers. The margin
        // reaches past the column's border to the board's gutter, so scrolling
        // to a card shows its whole column.
        className={clsx(
          'scroll-mx-[9px] border-b border-border/40',
          // Off-screen cards skip style and layout: every layout read (opening a
          // conversation, positioning a menu) otherwise lays out the whole board.
          // `auto` keeps a card's real height once it has rendered. Off on
          // WebKitGTK, which can leave a card blank after it scrolls into view.
          !isWebKitGtk && '[content-visibility:auto] [contain-intrinsic-size:auto_67px]',
        )}
        bulkSelectable={bulkSelectable}
        bulkSelected={bulkSelected}
        onSelect={(event) => {
          if (!bulkSelectable && (event.metaKey || event.ctrlKey)) {
            openInNewTab()
            return
          }
          if (bulkEnabled && event.shiftKey) {
            onBulkRangeSelect?.(thread)
            return
          }
          if (bulkSelectable) {
            onBulkModeSelect?.(thread)
            return
          }
          onBulkPlainSelect?.()
          // Draft replies open in context; standalone drafts resume in composer.
          if (isDraftFolder(thread.folder_id, thread.account_id)) {
            ui$.selectedThread.set(thread.thread_id)
            kanban$.paneThreadId.set(thread.thread_id)
            kanban$.paneColumnKey.set(kanbanBoardColumnKey(boardId, column))
            ui$.mobilePane.set('conversation')
            void openDraftConversationOrCompose(thread)
            return
          }
          if (starredFeed) {
            // Feed rows carry their full body: open the item in a reader tab.
            // Mail rows are ordinary threads and open like any other card.
            openInNewTab()
            return
          }
          focusKanbanThreadFolder(thread.folder_id)
          // The pane's card is the conversation behind the tabs, so a card kept
          // in a tab leaves it be, and its column too (see setKanbanPaneCard).
          setKanbanPaneCard(showPickedThread(thread.thread_id), thread.thread_id, kanbanBoardColumnKey(boardId, column))
        }}
        onKeep={() => {
          // A draft's first click already resumed it in the composer, and a
          // starred feed item's opened its reader tab.
          if (bulkSelectable || starredFeed || isDraftFolder(thread.folder_id, thread.account_id)) return
          keepThread(thread)
          // Keeping the card in Current carries its column over (keepCurrentTab).
          // A card in Current other than this one keeps its own column.
          setKanbanPaneCard(false, thread.thread_id, kanbanBoardColumnKey(boardId, column))
        }}
        onContextMenu={(event) => {
          if (bulkSelectable) {
            event.preventDefault()
            event.stopPropagation()
            onBulkContextMenu?.(thread, event)
            return
          }
          onOpenMenu(event, thread, ownerKey)
        }}
      />
    </div>
  )
})

export function KanbanDragPreview({
  thread,
  column,
  copy = false,
  count = 1,
}: {
  thread: Message
  column: KanbanColumn
  /** The drag copies rather than moves (the copy modifier is held). */
  copy?: boolean
  /** How many cards are carried; more than one reads as a stack. */
  count?: number
}) {
  const accounts = useValue(accounts$)

  return (
    <div
      className={`relative w-[310px] max-w-[calc(100vw-32px)] opacity-95 shadow-2xl ${copy ? 'cursor-copy' : 'cursor-grabbing'}`}
    >
      {count > 1 && (
        <div className="absolute inset-0 translate-x-1.5 translate-y-1.5 rounded-lg border border-border bg-chats shadow-lg" />
      )}
      {copy && (
        <span
          data-testid="kanban-drag-copy"
          className="absolute -right-2 -top-2 z-10 flex h-5 w-5 items-center justify-center rounded-full bg-accent text-white shadow-md"
        >
          <Plus size={13} strokeWidth={2.5} />
        </span>
      )}
      {count > 1 && (
        <span
          data-testid="kanban-drag-count"
          className={`absolute -top-2 z-10 flex h-5 min-w-5 items-center justify-center rounded-full bg-accent px-1.5 text-[11px] font-semibold text-white shadow-md ${copy ? 'right-5' : '-right-2'}`}
        >
          {count}
        </span>
      )}
      <ThreadListItem
        thread={thread}
        badgeAccount={
          column.accountId === 'unified' ? accounts.find((item) => item.id === thread.account_id) : undefined
        }
        className="relative rounded-lg border border-border bg-chats shadow-lg overflow-hidden"
        onSelect={() => undefined}
      />
    </div>
  )
}
