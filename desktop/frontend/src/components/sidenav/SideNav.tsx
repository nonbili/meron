import { useState } from 'react'
import type { DragEvent } from 'react'
import {
  CalendarClock,
  CalendarDays,
  CheckCheck,
  Mail,
  SquareCheckBig,
  MoreHorizontal,
  EyeOff,
  Settings2,
  SquarePen,
  Users,
} from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { useTranslation } from '../../lib/i18n'
import { formatShortcut, isMac, RAIL_SHORTCUT_IDS } from '../../lib/shortcuts'
import { DndContext, closestCenter, KeyboardSensor, PointerSensor, useSensor, useSensors } from '@dnd-kit/core'
import type { DragEndEvent } from '@dnd-kit/core'
import { SortableContext, sortableKeyboardCoordinates, verticalListSortingStrategy } from '@dnd-kit/sortable'
import { restrictToVerticalAxis } from '@dnd-kit/modifiers'
import { accounts$, isSendableAccount } from '../../states/accounts'
import { openComposeTab } from '../../states/compose'
import { moveFeed, RSS_FEED_DRAG_TYPE } from '../../states/feeds'
import { kanban$, openMailAccount, reorderKanbanBoards, selectKanbanBoard } from '../../states/kanban'
import { toggleContactsPanel } from '../../states/contacts'
import { chats$, listedAccount, openChats } from '../../states/chats'
import { mail$ } from '../../states/mail'
import { moveRailAccount, railAccounts, railItems, railShowsAllChats, railSlot, type RailItem } from '../../states/rail'
import { markUnifiedInboxRead } from '../../states/mailFlags'
import { inboxUnread } from '../../states/mailFolders'
import { settings$, setCalendarSideNavVisible, setUnifiedInboxSideNavVisible } from '../../states/settings'
import { calendarPanelShowing, openCalendar, toggleCalendarPanel } from '../../states/calendar'
import { useNarrowWindow } from '../../lib/useNarrowWindow'
import { toggleTasksPanel } from '../../states/tasks'
import { openSettingsAt, ui$ } from '../../states/ui'
import { QuickSettingsMenu } from './QuickSettingsMenu'
import { ProfileSwitcher } from './ProfileSwitcher'
import { SortableBoard, SortableAccount, SortableChatAccount, railIndicator, railTileShape } from './SortableRailItems'
import { UnreadCountBadge } from './UnreadCountBadge'
import { RailContextMenu, RailMenuItem } from './RailContextMenu'
import { AccountContextMenu } from './AccountContextMenu'
import { ChatAccountContextMenu } from './ChatAccountContextMenu'
import { BoardContextMenu } from './BoardContextMenu'
import { CustomViewDialog } from './CustomViewDialog'
import { CustomViewRail } from './CustomViewRail'
import { BoardDialog, type BoardDialogState } from './BoardDialog'
import { useTitleBar } from '../titlebar/TitleBar'
import { ScheduledMailButton } from '../scheduled/ScheduledMail'
import { ChatsButton } from '../chats/ChatsButton'
import { useScheduledSummary } from '../../states/scheduled'
import type { Account } from '../../types'

// Every rail divider sits 9px from its neighbours, except the compose button's,
// which lines up with the 48px header borders and so sits 6px under the button.
const railDivider = 'h-px w-8 shrink-0 bg-sidenav-ink/10'

// Stable, so a re-render doesn't hand dnd-kit new sensors (see KanbanView).
const POINTER_SENSOR_OPTIONS = { activationConstraint: { distance: 5 } }
// Enter is for opening a tile.
const KEYBOARD_SENSOR_OPTIONS = {
  coordinateGetter: sortableKeyboardCoordinates,
  keyboardCodes: { start: ['Space'], cancel: ['Escape'], end: ['Space', 'Enter', 'Tab'] },
}

export function SideNav() {
  const { t } = useTranslation()
  const accounts = useValue(accounts$)
  useValue(settings$.shortcutOverrides)
  const tasksEnabled = useValue(settings$.tasksEnabled)
  const tasksPanelOpen = useValue(ui$.tasksPanelOpen)
  const calendarEnabled = useValue(settings$.calendarEnabled)
  const calendarOpen = useValue(ui$.calendarOpen)
  // The full calendar, Scheduled and chats each take the main pane over whatever the rail had selected.
  const scheduledOpen = useValue(ui$.scheduledOpen)
  const chatsOpen = useValue(ui$.chatsOpen)
  const mainViewOpen = calendarOpen || scheduledOpen || chatsOpen
  const contactsOpen = useValue(ui$.contactsOpen)
  const showCalendar = useValue(settings$.showCalendarInSideNav) && calendarEnabled
  // The tile shows while anything is scheduled, and stays while its view is open (see ScheduledMailButton).
  const hasScheduled = useScheduledSummary().count > 0 || scheduledOpen
  const hasPinned = showCalendar || hasScheduled
  const calendarPanelOpen = useValue(ui$.calendarPanelOpen)
  const narrow = useNarrowWindow()
  // The utility button toggles the panel, or the full view on a narrow window
  // where the panel cannot show.
  const calendarButtonPressed = narrow ? calendarOpen : calendarPanelShowing(calendarPanelOpen, calendarOpen, narrow)
  const boards = useValue(settings$.kanbanBoards)
  const showUnifiedInbox = useValue(settings$.showUnifiedInboxInSideNav)
  const showUnreadBadge = useValue(settings$.showUnreadAccountBadge)
  const foldersByAccount = useValue(mail$.foldersByAccount)
  const activeBoardId = useValue(kanban$.activeBoardId)
  const selectedAccount = useValue(ui$.selectedAccount)
  const hasSendableAccount = accounts.some(isSendableAccount)
  // Tasks and the more menu live in Meron's own title bar when there is one.
  const titleBar = useTitleBar()
  const utilities = !titleBar
  // Right-click context menu anchored at the cursor for one account.
  const [menu, setMenu] = useState<{ id: string; x: number; y: number } | null>(null)
  const menuAccount = menu ? accounts.find((acc) => acc.id === menu.id) : null
  const chatAccounts = useValue(chats$.accounts)
  const menuChat = menu ? chatAccounts.find((one) => one.id === menu.id) : null
  const [boardMenu, setBoardMenu] = useState<{ id: string; x: number; y: number } | null>(null)
  const menuBoard = boardMenu ? boards.find((board) => board.id === boardMenu.id) : null
  const [boardDialog, setBoardDialog] = useState<BoardDialogState | null>(null)
  const [unifiedMenu, setUnifiedMenu] = useState<{ x: number; y: number } | null>(null)
  const [markingUnifiedRead, setMarkingUnifiedRead] = useState(false)
  const [calendarMenu, setCalendarMenu] = useState<{ x: number; y: number } | null>(null)
  // Bottom "more" menu holding the view switcher and theme settings.
  const [moreMenu, setMoreMenu] = useState<{ x: number; y: number } | null>(null)

  // Starred is a folder of the unified view, reachable from the column's folder
  // switcher, so the rail button covers it too.
  const isUnifiedActive = !mainViewOpen && !activeBoardId && selectedAccount === 'unified'
  const unifiedUnread = accounts.reduce(
    (sum, account) => (account.included_in_unified !== false ? sum + inboxUnread(foldersByAccount[account.id]) : sum),
    0,
  )
  const sideNavAccounts = useValue(railAccounts)
  const showAllChats = useValue(railShowsAllChats)
  const hasTop = showUnifiedInbox || showAllChats
  const openChatAccount = useValue(() => (ui$.chatsOpen.get() ? listedAccount()?.id : undefined))
  const viewCount = useValue(() => settings$.customViews.get().length)
  const [addingView, setAddingView] = useState(false)
  const hasBoards = boards.length > 0
  const hasAccounts = sideNavAccounts.length > 0
  const items = useValue(railItems)
  const railShortcut = (kind: RailItem['kind'], itemId = '') => {
    const id = RAIL_SHORTCUT_IDS[railSlot(items, kind, itemId)]
    return id ? formatShortcut(id).join(isMac ? '' : '+') : undefined
  }

  const isRssAccount = (account: { provider: string; auth_type: string }) =>
    account.provider === 'rss' || account.auth_type === 'rss'

  function parseFeedDrag(event: DragEvent): { threadId: string; accountId?: string } | null {
    if (!Array.from(event.dataTransfer.types).includes(RSS_FEED_DRAG_TYPE)) return null
    try {
      const raw = event.dataTransfer.getData(RSS_FEED_DRAG_TYPE)
      const parsed = JSON.parse(raw) as { threadId?: string; accountId?: string }
      if (!parsed.threadId) return null
      return { threadId: parsed.threadId, accountId: parsed.accountId }
    } catch {
      return null
    }
  }

  function handleFeedDragOver(event: DragEvent<HTMLDivElement>, account: Account) {
    if (!isRssAccount(account)) return
    const payload = parseFeedDrag(event)
    if (!payload || payload.accountId === account.id) return
    event.preventDefault()
    event.dataTransfer.dropEffect = 'move'
  }

  function handleFeedDrop(event: DragEvent<HTMLDivElement>, account: Account) {
    if (!isRssAccount(account)) return
    const payload = parseFeedDrag(event)
    if (!payload || payload.accountId === account.id) return
    event.preventDefault()
    event.stopPropagation()
    void moveFeed(payload.threadId, account.id)
  }

  const sensors = useSensors(
    useSensor(PointerSensor, POINTER_SENSOR_OPTIONS),
    useSensor(KeyboardSensor, KEYBOARD_SENSOR_OPTIONS),
  )

  function handleDragEnd(event: DragEndEvent) {
    const { active, over } = event
    if (over && active.id !== over.id) moveRailAccount(String(active.id), String(over.id))
  }

  function handleBoardDragEnd(event: DragEndEvent) {
    const { active, over } = event
    if (over && active.id !== over.id) {
      const oldIndex = boards.findIndex((board) => board.id === active.id)
      const newIndex = boards.findIndex((board) => board.id === over.id)
      reorderKanbanBoards(oldIndex, newIndex)
    }
  }

  const selectAccount = (id: string, folderId = 'inbox') => openMailAccount(id, folderId)

  return (
    <aside
      data-tooltip-side="right"
      className={`flex w-[3.75rem] shrink-0 flex-col items-center bg-sidenav px-0 pb-4 max-[768px]:hidden select-none ${titleBar ? 'pt-[calc(5px+var(--me-frame-border-width))]' : 'pt-[10px]'}`}
      onContextMenu={(event) => {
        if (event.defaultPrevented) return
        event.preventDefault()
        setMoreMenu({ x: event.clientX, y: event.clientY })
      }}
    >
      {hasSendableAccount && (
        <>
          <button
            // An action, not a destination: it stays round where the rail's
            // tiles square up, and lifts on hover instead.
            className="flex h-9 w-9 shrink-0 items-center justify-center rounded-full bg-accent text-accent-label transition-[background-color,color,box-shadow] duration-200 ease-out hover:bg-accent-hover hover:text-accent-hover-label hover:shadow-md cursor-pointer"
            onClick={() => openComposeTab()}
            title={[t('composer.actions.newMessage'), formatShortcut('compose.new').join(isMac ? '' : '+')]
              .filter(Boolean)
              .join(' — ')}
            aria-label={t('composer.actions.newMessage')}
          >
            <SquarePen size={18} />
          </button>
          {/* 5 + 36 + 6 aligns with the 48px header's bottom border, plus the
            content frame's border where the theme draws one, and 4px more
            under the system title bar, where the frame stands clear of the
            top edge and always has its border. */}
          <div className={`mt-[6px] ${railDivider}`} />
        </>
      )}
      <div className="flex min-h-0 w-full flex-1 flex-col items-center overflow-y-auto no-scrollbar py-[9px]">
        {/* Unified Inbox Home Button */}
        {showUnifiedInbox && (
          <div className="relative w-full flex justify-center group">
            {railIndicator(isUnifiedActive)}
            <div className="relative">
              <button
                className={`flex h-10 w-10 items-center justify-center cursor-pointer ${railTileShape(isUnifiedActive)} ${
                  isUnifiedActive
                    ? 'bg-accent text-accent-label'
                    : 'bg-sidenav-ink/10 text-sidenav-ink/60 group-hover:bg-sidenav-ink/20 group-hover:text-sidenav-ink'
                }`}
                onClick={() => selectAccount('unified')}
                onContextMenu={(event) => {
                  event.preventDefault()
                  event.stopPropagation()
                  setUnifiedMenu({ x: event.clientX, y: event.clientY })
                }}
                title={`${t('settings.sideNav.showUnifiedInbox')} (${railShortcut('unified')})`}
              >
                <Mail size={19} />
              </button>
              {showUnreadBadge && <UnreadCountBadge count={unifiedUnread} />}
            </div>
          </div>
        )}

        {showAllChats && (
          <ChatsButton
            variant="rail"
            shortcut={railShortcut('chats')}
            className={showUnifiedInbox ? 'mt-3' : undefined}
          />
        )}

        {hasTop && (viewCount > 0 || hasBoards || hasAccounts) && <div className={`my-[9px] ${railDivider}`} />}

        {viewCount > 0 && (
          <CustomViewRail
            activeAccount={mainViewOpen || activeBoardId ? '' : selectedAccount}
            shortcut={(id) => railShortcut('view', id)}
          />
        )}

        {viewCount > 0 && (hasBoards || hasAccounts) && <div className={`my-[9px] ${railDivider}`} />}

        {/* Kanban Boards */}
        {hasBoards && (
          <div className="flex flex-col gap-3 w-full items-center">
            <DndContext
              sensors={sensors}
              collisionDetection={closestCenter}
              onDragEnd={handleBoardDragEnd}
              modifiers={[restrictToVerticalAxis]}
            >
              <SortableContext items={boards.map((board) => board.id)} strategy={verticalListSortingStrategy}>
                {boards.map((board) => (
                  <SortableBoard
                    key={board.id}
                    board={board}
                    shortcut={railShortcut('board', board.id)}
                    active={!mainViewOpen && board.id === activeBoardId}
                    onSelect={() => selectKanbanBoard(board.id)}
                    onContextMenu={(e) => {
                      e.preventDefault()
                      e.stopPropagation()
                      setBoardMenu({ id: board.id, x: e.clientX, y: e.clientY })
                    }}
                  />
                ))}
              </SortableContext>
            </DndContext>
          </div>
        )}

        {hasBoards && hasAccounts && <div className={`my-[9px] ${railDivider}`} />}

        {/* Accounts List */}
        {hasAccounts && (
          <div className="flex flex-col gap-3 w-full items-center">
            <DndContext
              sensors={sensors}
              collisionDetection={closestCenter}
              onDragEnd={handleDragEnd}
              modifiers={[restrictToVerticalAxis]}
            >
              <SortableContext items={sideNavAccounts.map((acc) => acc.id)} strategy={verticalListSortingStrategy}>
                {sideNavAccounts.map(({ id, account, chat }) =>
                  chat ? (
                    <SortableChatAccount
                      key={id}
                      account={chat}
                      shortcut={railShortcut('chat', id)}
                      active={!calendarOpen && !scheduledOpen && id === openChatAccount}
                      onSelect={() => openChats(id)}
                      onContextMenu={(e) => {
                        e.preventDefault()
                        e.stopPropagation()
                        setMenu({ id, x: e.clientX, y: e.clientY })
                      }}
                    />
                  ) : account ? (
                    <SortableAccount
                      key={account.id}
                      account={account}
                      shortcut={railShortcut('account', id)}
                      active={!mainViewOpen && !activeBoardId && account.id === selectedAccount}
                      onSelect={() => selectAccount(account.id)}
                      onContextMenu={(e) => {
                        e.preventDefault()
                        e.stopPropagation()
                        setMenu({ id: account.id, x: e.clientX, y: e.clientY })
                      }}
                      onFeedDragOver={handleFeedDragOver}
                      onFeedDrop={handleFeedDrop}
                    />
                  ) : null,
                )}
              </SortableContext>
            </DndContext>
          </div>
        )}
      </div>

      {/* The full calendar: a view, like the unified inbox and the boards, so a
        destination in the rail, but not mail, so pinned under their scrolling
        list rather than in it — always in the same place, never scrolled away.
        It has no number shortcut; those count the items above. The panel
        toggle among the utilities (or in the title bar) has its own icon. */}
      {hasPinned && (hasTop || hasBoards || hasAccounts) && <div className={`mb-[9px] ${railDivider}`} />}
      {/* Mail waiting to go out sits above the calendar, pinned with it so the
        reminder never scrolls away, and only while there is some. */}
      <ScheduledMailButton variant="rail" className={showCalendar ? 'mb-3' : undefined} />
      {showCalendar && (
        <>
          <div className="relative flex w-full justify-center group">
            {railIndicator(calendarOpen)}
            <button
              type="button"
              className={`flex h-10 w-10 items-center justify-center cursor-pointer ${railTileShape(calendarOpen)} ${
                calendarOpen
                  ? 'bg-accent text-accent-label'
                  : 'bg-sidenav-ink/10 text-sidenav-ink/60 group-hover:bg-sidenav-ink/20 group-hover:text-sidenav-ink'
              }`}
              onClick={openCalendar}
              onContextMenu={(event) => {
                event.preventDefault()
                event.stopPropagation()
                setCalendarMenu({ x: event.clientX, y: event.clientY })
              }}
              title={t('calendar.title')}
              aria-label={t('calendar.title')}
              aria-current={calendarOpen ? 'page' : undefined}
            >
              <CalendarDays size={19} />
            </button>
          </div>
        </>
      )}

      {utilities && (hasTop || hasBoards || hasAccounts || hasPinned) && (
        <div className={`${hasPinned ? 'my-[9px]' : 'mb-[9px]'} ${railDivider}`} />
      )}

      {/* Utilities */}
      {utilities && (
        <div className="flex flex-col gap-3 items-center">
          <button
            type="button"
            onClick={toggleContactsPanel}
            title={t('contacts.title')}
            aria-label={t('contacts.title')}
            aria-pressed={contactsOpen}
            className={`flex h-10 w-10 items-center justify-center rounded-xl cursor-pointer ${contactsOpen ? 'bg-sidenav-ink/20 text-sidenav-ink' : 'bg-sidenav-ink/10 text-sidenav-ink/60 hover:bg-sidenav-ink/20'}`}
          >
            <Users size={18} />
          </button>
          {calendarEnabled && (
            <button
              type="button"
              className={`flex h-10 w-10 items-center justify-center rounded-xl transition-colors cursor-pointer ${
                calendarButtonPressed
                  ? 'bg-sidenav-ink/20 text-sidenav-ink'
                  : 'bg-sidenav-ink/10 text-sidenav-ink/60 hover:bg-sidenav-ink/20 hover:text-sidenav-ink'
              }`}
              onClick={toggleCalendarPanel}
              title={t('calendar.panel')}
              aria-label={t('calendar.panel')}
              aria-pressed={calendarButtonPressed}
            >
              <CalendarClock size={18} />
            </button>
          )}
          {tasksEnabled && (
            <button
              type="button"
              className="flex h-10 w-10 items-center justify-center rounded-xl bg-sidenav-ink/10 text-sidenav-ink/60 transition-colors hover:bg-sidenav-ink/20 hover:text-sidenav-ink cursor-pointer max-[900px]:hidden"
              onClick={toggleTasksPanel}
              title={t('tasks.title')}
              aria-label={t('tasks.title')}
              aria-pressed={tasksPanelOpen}
            >
              <SquareCheckBig size={18} />
            </button>
          )}
          <button
            className={`flex h-10 w-10 items-center justify-center rounded-xl transition-all duration-150 cursor-pointer ${
              moreMenu
                ? 'bg-sidenav-ink/20 text-sidenav-ink'
                : 'bg-sidenav-ink/10 text-sidenav-ink/60 hover:bg-sidenav-ink/20 hover:text-sidenav-ink'
            }`}
            onClick={(e) => {
              const rect = e.currentTarget.getBoundingClientRect()
              setMoreMenu({ x: rect.right + 8, y: rect.top })
            }}
            title={t('common.more')}
          >
            <MoreHorizontal size={18} />
          </button>
        </div>
      )}

      {/* The open profile, at the foot of the rail whichever title bar holds
        the utilities: a click from switching (Android's drawer title). */}
      <ProfileSwitcher
        // Set apart from the rail's tiles above it, as its groups are.
        dividerClassName={`${utilities ? 'mt-3' : 'mt-[9px]'} mb-[9px] ${railDivider}`}
        className={`flex h-10 w-10 shrink-0 items-center justify-center rounded-xl bg-sidenav-ink/10 text-sidenav-ink/60 transition-colors hover:bg-sidenav-ink/20 hover:text-sidenav-ink cursor-pointer`}
      />

      {/* Bottom "more" menu: view switcher + theme settings */}
      {moreMenu && (
        <QuickSettingsMenu
          anchor={{ x: moreMenu.x, y: moreMenu.y, placement: 'up' }}
          onAddView={hasSendableAccount ? () => setAddingView(true) : undefined}
          onAddKanbanBoard={() => setBoardDialog({ mode: 'create', name: t('kanban.board.defaultName') })}
          onClose={() => setMoreMenu(null)}
        />
      )}

      {unifiedMenu && (
        <RailContextMenu x={unifiedMenu.x} y={unifiedMenu.y} onClose={() => setUnifiedMenu(null)}>
          <RailMenuItem
            className="disabled:cursor-not-allowed disabled:opacity-50"
            disabled={unifiedUnread === 0 || markingUnifiedRead}
            icon={<CheckCheck size={13} className="text-secondary" />}
            label={t('threads.actions.markAllAsRead')}
            onClick={async () => {
              setUnifiedMenu(null)
              setMarkingUnifiedRead(true)
              try {
                await markUnifiedInboxRead()
              } finally {
                setMarkingUnifiedRead(false)
              }
            }}
          />
          <RailMenuItem
            icon={<EyeOff size={13} className="text-secondary" />}
            label={t('sidenav.actions.hideFromSideNav')}
            onClick={() => {
              setUnifiedInboxSideNavVisible(false)
              setUnifiedMenu(null)
            }}
          />
        </RailContextMenu>
      )}

      {calendarMenu && (
        <RailContextMenu x={calendarMenu.x} y={calendarMenu.y} onClose={() => setCalendarMenu(null)}>
          <RailMenuItem
            icon={<Settings2 size={13} className="text-secondary" />}
            label={t('calendar.manageCalendars')}
            onClick={() => {
              setCalendarMenu(null)
              openSettingsAt('calendars', '')
            }}
          />
          <RailMenuItem
            icon={<EyeOff size={13} className="text-secondary" />}
            label={t('sidenav.actions.hideFromSideNav')}
            onClick={() => {
              setCalendarSideNavVisible(false)
              setCalendarMenu(null)
            }}
          />
        </RailContextMenu>
      )}

      {menu && menuAccount && (
        <AccountContextMenu account={menuAccount} x={menu.x} y={menu.y} onClose={() => setMenu(null)} />
      )}

      {menu && menuChat && (
        <ChatAccountContextMenu account={menuChat} x={menu.x} y={menu.y} onClose={() => setMenu(null)} />
      )}

      {boardMenu && menuBoard && (
        <BoardContextMenu board={menuBoard} x={boardMenu.x} y={boardMenu.y} onClose={() => setBoardMenu(null)} />
      )}

      {addingView && <CustomViewDialog onClose={() => setAddingView(false)} />}

      {boardDialog && (
        <BoardDialog state={boardDialog} onChange={setBoardDialog} onClose={() => setBoardDialog(null)} />
      )}
    </aside>
  )
}
