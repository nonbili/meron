import { useEffect, useRef, useState, type ReactNode, type RefObject } from 'react'
import { useTranslation } from '../../lib/i18n'
import { Dialog } from './Dialog'
import type { LucideIcon } from 'lucide-react'
import {
  CalendarDays,
  ChevronRight,
  CircleAlert,
  Wrench,
  X,
  SlidersHorizontal,
  Plus,
  Columns3,
  Lock,
  Pause,
  BellOff,
  MessagesSquare,
  ListFilter,
  Network,
  RefreshCw,
  Server,
  SquarePen,
} from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { ui$, type SetupMode } from '../../states/ui'
import {
  accounts$,
  accountsLocked,
  addLocalAccount,
  isLocalAccountId,
  mailboxesAddable,
  offersFeeds,
  offersMcp,
} from '../../states/accounts'
import { settings$, type KanbanBoard } from '../../states/settings'
import { createKanbanBoard } from '../../states/kanban'
import type { Account } from '../../types'
import { AccountAvatar } from '../avatar/AccountAvatar'
import { IconButton } from '../button/IconButton'
import { BoardPanel } from './BoardSettingsPanel'
import { McpSettingsPanel } from './McpSettingsPanel'
import { EncryptionSettingsPage } from '../crypto/EncryptionSettingsPage'
import { RulesPanel } from './RulesPanel'
import { SettingsSearchField, SettingsSearchResults, useSettingsSearch } from './SettingsSearch'
import { AccountPanel, accountMeta, isRssAccount } from './AccountPanel'
import { SettingsGeneralSection } from './SettingsGeneralSection'
import { SettingsCalendarsTasksSection } from './SettingsCalendarsTasksSection'
import { SettingsMessagesSection } from './SettingsMessagesSection'
import { SettingsComposerSection } from './SettingsComposerSection'
import { SyncSettingsPanel } from './SyncSettingsPanel'
import { ProfilesSettingsPanel } from './ProfilesSettingsPanel'
import { ChatAccountPanel } from '../chats/ChatAccountPanel'
import { ServiceIcon } from '../chats/ServiceIcon'
import { serviceName, useChatLabels } from '../chats/labels'
import { addChatAccount, canCompare, chats$ } from '../../states/chats'
import { mediaUrl } from '../../lib/composerMedia'
import type { ChatAccount } from '../../generated/protocol'
import { Avatar } from '../avatar/Avatar'
import { openProfile } from '../../lib/profileStorage'
import { isArrowKey, isBareKeystroke, isTyping, matchShortcut } from '../../lib/shortcuts'

export { AccountPanel } from './AccountPanel'

// General uses the empty selection; Messages, Composer, Rules and MCP have ids of
// their own. Account and board IDs share the selection state with these
// settings sections.
type SectionId = 'general' | 'messages' | 'composer' | 'rules'
const SECTIONS: { id: SectionId; labelKey: string; icon: LucideIcon }[] = [
  { id: 'general', labelKey: 'settings.sections.general', icon: SlidersHorizontal },
  { id: 'messages', labelKey: 'settings.sections.messages', icon: MessagesSquare },
  { id: 'composer', labelKey: 'settings.sections.composer', icon: SquarePen },
  { id: 'rules', labelKey: 'rules.title', icon: ListFilter },
]
const PAGE_IDS = new Set<string>([
  'messages',
  'composer',
  'rules',
  'sync',
  'mcp',
  'encryption',
  'calendars',
  'profiles',
])

export function SettingsDialog() {
  const { t } = useTranslation()
  const accounts = useValue(accounts$)
  const locked = useValue(accountsLocked)
  const addable = useValue(mailboxesAddable)
  const feeds = useValue(offersFeeds)
  const mcp = useValue(offersMcp)
  const boards = useValue(settings$.kanbanBoards)
  const chatLabel = useChatLabels()
  const chatAccounts = useValue(chats$.accounts)
  const canAddChats = useValue(() => chats$.services.get().length > 0)
  // The selected account or board id ("" = General; account, board, and section
  // ids never collide). Kept in shared state so flows outside the dialog (e.g.
  // saving a new account, the board context menu) can navigate the panel.
  const selected = useValue(ui$.accountSettingsId)
  const selectGeneral = () => ui$.accountSettingsId.set('')
  const selectAccount = (id: string) => ui$.accountSettingsId.set(id)

  const selectedAccount = accounts.find((acc) => acc.id === selected)
  const selectedChatAccount = chatAccounts.find((acc) => acc.id === selected)
  const selectedBoard = !selectedAccount ? boards.find((board) => board.id === selected) : undefined
  // A removed account/board (or a stale id) falls back to General.
  const activeKey: string =
    selectedAccount ||
    selectedChatAccount ||
    selectedBoard ||
    (PAGE_IDS.has(selected) && !(locked && selected === 'sync') && (mcp || selected !== 'mcp'))
      ? selected
      : 'general'

  const mailAccounts = accounts.filter((acc) => !isRssAccount(acc) && !isLocalAccountId(acc.id))
  const feedAccounts = accounts.filter(isRssAccount)
  const localAccounts = accounts.filter((acc) => isLocalAccountId(acc.id))
  const contentRef = useRef<HTMLDivElement>(null)
  useRevealSettingRow(contentRef, activeKey)
  const [query, setQuery] = useState('')
  const search = useSettingsSearch(query)
  const searchRef = useRef<HTMLInputElement>(null)

  // Remember the page shown on close so reopening Settings returns to it (in
  // memory only; a restart starts on General). Saving the displayed page, not
  // the raw id, drops a removed account's id instead of reviving it later.
  const onClose = () => {
    ui$.accountSettingsId.set(activeKey === 'general' ? '' : activeKey)
    ui$.settingsOpen.set(false)
  }

  // Open the add-account dialog layered on top of Settings (Settings stays open
  // underneath, so cancelling or saving returns here).
  const onAddAccount = (mode: SetupMode) => {
    ui$.setupMode.set(mode)
    chats$.adding.set(null)
    ui$.setupOpen.set(true)
  }

  return (
    <Dialog
      onClose={() => {
        if (!ui$.setupOpen.peek()) onClose()
      }}
      // A search first, wherever the keyboard is: a result opened moves it to
      // the setting.
      onEscape={() => {
        if (ui$.setupOpen.peek()) return
        if (query) {
          setQuery('')
          searchRef.current?.focus()
        } else onClose()
      }}
      onKeyDown={(event) => {
        // Not from a dialog over this one, whose keys bubble here too.
        if (!event.currentTarget.contains(event.target as Node)) return
        const key = event.nativeEvent
        if (key.isComposing || key.keyCode === 229 || matchShortcut(key) !== 'search.thread') return
        // Bound to a key that types or moves the caret, it does that in a field.
        if ((isBareKeystroke(key) || isArrowKey(key.key)) && isTyping(event.target)) return
        event.preventDefault()
        event.stopPropagation()
        searchRef.current?.select()
        searchRef.current?.focus()
      }}
      aria-label={t('settings.label')}
      backdropClassName="bg-black/35"
      className="border-border/80 max-w-4xl h-[760px] max-h-[92vh] shadow-black/20 dark:shadow-black/45 flex flex-col overflow-hidden"
    >
      {/* Header */}
      <div className="flex items-center justify-between gap-4 px-6 py-4.5 border-b border-border/60 shrink-0 bg-chats/95">
        <div className="min-w-0">
          <h2 className="text-base font-bold tracking-tight leading-tight">{t('settings.label')}</h2>
        </div>
        <IconButton icon={X} iconSize={16} label={t('buttons.close')} size="sm" onClick={onClose} />
      </div>

      {/* Body: nav rail + content */}
      <div className="flex flex-1 min-h-0">
        {/* Nav rail */}
        <div className="flex w-56 shrink-0 flex-col border-r border-border/60 bg-raised/70">
          <div className="shrink-0 px-3.5 pt-3.5">
            <SettingsSearchField inputRef={searchRef} query={query} onQuery={setQuery} search={search} />
          </div>
          {search.searching && (
            <div className="min-h-0 flex-1 overflow-y-auto p-3.5">
              <SettingsSearchResults search={search} />
            </div>
          )}
          {/* Kept while searching, so what was unfolded and scrolled to stays. */}
          <nav
            hidden={search.searching}
            className={`min-h-0 flex-1 flex-col gap-1 overflow-y-auto p-3.5 ${search.searching ? '' : 'flex'}`}
          >
            {SECTIONS.map(({ id, labelKey, icon: Icon }) => (
              <NavItem
                key={id}
                active={activeKey === id}
                onClick={id === 'general' ? selectGeneral : () => selectAccount(id)}
              >
                <Icon size={15} className="shrink-0" />
                <span className="truncate">{t(labelKey)}</span>
              </NavItem>
            ))}

            <NavItem active={activeKey === 'calendars'} onClick={() => selectAccount('calendars')}>
              <CalendarDays size={15} className="shrink-0" />
              <span>{t('settings.calendars.nav')}</span>
            </NavItem>
            <NavItem active={activeKey === 'encryption'} onClick={() => selectAccount('encryption')}>
              <Lock size={15} className="shrink-0" />
              <span>{t('crypto.peers.nav')}</span>
            </NavItem>
            <AdvancedGroup activeKey={activeKey}>
              {/* Syncing devices would bring a shared demo other accounts. */}
              {!locked && (
                <NavItem active={activeKey === 'sync'} onClick={() => selectAccount('sync')}>
                  <RefreshCw size={15} className="shrink-0" />
                  <span>{t('sync.title')}</span>
                </NavItem>
              )}
              {/* The desktop app's: its page names the profile it is on. */}
              {openProfile() !== null && (
                <NavItem active={activeKey === 'profiles'} onClick={() => selectAccount('profiles')}>
                  <Network size={15} className="shrink-0" />
                  <span>{t('profiles.title')}</span>
                </NavItem>
              )}
              {mcp && (
                <NavItem active={activeKey === 'mcp'} onClick={() => selectAccount('mcp')}>
                  <Server size={15} className="shrink-0" />
                  <span>{t('mcp.title')}</span>
                </NavItem>
              )}
            </AdvancedGroup>
            <BoardGroup boards={boards} activeKey={activeKey} onSelect={selectAccount} />
            <AccountGroup
              label={t('settings.sections.mailAccounts')}
              accounts={mailAccounts}
              activeKey={activeKey}
              onSelect={selectAccount}
              onAdd={addable ? () => onAddAccount('gmail') : undefined}
              emptyLabel={t('settings.sections.noMailAccounts')}
            />
            {/* Not where the build has no chat services. */}
            {(canAddChats || chatAccounts.length > 0) && (
              <NavGroup
                label={chatLabel('accounts')}
                onAdd={canAddChats ? () => addChatAccount('') : undefined}
                emptyLabel={chatLabel('noAccounts')}
              >
                {chatAccounts.map((account) => (
                  <ChatAccountNavItem
                    key={account.id}
                    account={account}
                    active={activeKey === account.id}
                    onClick={() => selectAccount(account.id)}
                  />
                ))}
              </NavGroup>
            )}
            <AccountGroup
              label={t('settings.sections.feedAccounts')}
              accounts={feedAccounts}
              activeKey={activeKey}
              onSelect={selectAccount}
              onAdd={feeds ? () => onAddAccount('rss') : undefined}
              emptyLabel={t('settings.sections.noFeedAccounts')}
            />
            <AccountGroup
              label={t('settings.sections.localFolders')}
              accounts={localAccounts}
              activeKey={activeKey}
              onSelect={selectAccount}
              // There is one set of local folders: once added, nothing to add.
              onAdd={localAccounts.length === 0 && !locked ? () => void addLocalAccount() : undefined}
              emptyLabel={t('settings.sections.noLocalFolders')}
            />
          </nav>
        </div>

        {/* Content */}
        <div ref={contentRef} className="flex-1 min-w-0 overflow-y-auto bg-chats p-6">
          {selectedAccount ? (
            <AccountPanel account={selectedAccount} />
          ) : selectedChatAccount ? (
            <ChatAccountPanel key={selectedChatAccount.id} account={selectedChatAccount} />
          ) : selectedBoard ? (
            <BoardPanel board={selectedBoard} />
          ) : activeKey === 'profiles' ? (
            <ProfilesSettingsPanel />
          ) : activeKey === 'mcp' ? (
            <McpSettingsPanel />
          ) : activeKey === 'sync' ? (
            <SyncSettingsPanel />
          ) : selected === 'encryption' ? (
            <EncryptionSettingsPage />
          ) : selected === 'calendars' ? (
            <SettingsCalendarsTasksSection />
          ) : selected === 'messages' ? (
            <SettingsMessagesSection />
          ) : selected === 'composer' ? (
            <SettingsComposerSection />
          ) : selected === 'rules' ? (
            <RulesPanel />
          ) : (
            <SettingsGeneralSection />
          )}
        </div>
      </div>
    </Dialog>
  )
}

// Brings the row asked for by openSettingsAt (e.g. from the command palette)
// into view once its page is showing: scrolls to it, flashes it, and focuses
// its control so Space or Enter works it straight away. A row that comes late,
// once something is asked, is waited for a little, until the user goes on. One
// the page doesn't show (say, a platform-only one) leaves just the page open.
const REVEAL_WAIT_MS = 3000
const GOES_ON = ['keydown', 'pointerdown', 'wheel'] as const

function useRevealSettingRow(contentRef: RefObject<HTMLDivElement | null>, activeKey: string) {
  const reveal = useValue(ui$.settingsReveal)

  useEffect(() => {
    if (!reveal) return
    // After the page and the dialog's own initial focus have settled.
    const showRow = () => {
      const row = contentRef.current?.querySelector<HTMLElement>(`[data-setting-title="${CSS.escape(reveal)}"]`)
      if (!row) return false
      ui$.settingsReveal.set('')
      row.scrollIntoView({ block: 'center' })
      // Removed when the flash ends, so the next reveal of this row replays it.
      row.classList.add('setting-reveal')
      row.addEventListener('animationend', () => row.classList.remove('setting-reveal'), { once: true })
      // The row's own control, not its info tip: a field before any button
      // beside it (a number row's Reset), then a switch or segment. A group
      // whose content isn't all SettingRows falls back to its editor (the
      // signature's, past its toolbar), else its first real control.
      const control = [
        '[data-setting-control] :is(input, select, textarea)',
        '[data-setting-control] :is(button, [tabindex]:not([tabindex="-1"]))',
        '[contenteditable="true"]',
        'button, input, select, textarea',
      ].reduce<HTMLElement | null>((found, selector) => found ?? row.querySelector<HTMLElement>(selector), null)
      control?.focus({ preventScroll: true })
      return true
    }
    const giveUp = () => ui$.settingsReveal.set('')
    const late = new MutationObserver(() => void showRow())
    let timer: ReturnType<typeof setTimeout> | undefined
    const frame = requestAnimationFrame(() => {
      if (showRow()) return
      if (!contentRef.current) return giveUp()
      late.observe(contentRef.current, { childList: true, subtree: true })
      timer = setTimeout(giveUp, REVEAL_WAIT_MS)
      for (const type of GOES_ON) window.addEventListener(type, giveUp, true)
    })
    return () => {
      cancelAnimationFrame(frame)
      late.disconnect()
      clearTimeout(timer)
      for (const type of GOES_ON) window.removeEventListener(type, giveUp, true)
    }
  }, [reveal, activeKey, contentRef])
}

function NavItem({
  active,
  onClick,
  title,
  children,
}: {
  active: boolean
  onClick: () => void
  title?: string
  children: ReactNode
}) {
  const { t } = useTranslation()
  return (
    <button
      onClick={onClick}
      title={title}
      className={`flex min-h-9 items-center gap-2.5 rounded-xl border px-3 py-2 text-xs font-semibold transition-colors cursor-pointer text-left ${
        active
          ? 'bg-accent/10 border-accent/20 text-accent shadow-sm'
          : 'border-transparent text-secondary hover:text-primary hover:bg-hover/80'
      }`}
    >
      {children}
    </button>
  )
}

// The pages most never open: syncing devices, profiles, MCP access. Folded
// away until asked for, and open while one of them shows (the command
// palette can open one directly).
const ADVANCED_PAGES = new Set(['sync', 'profiles', 'mcp'])

function AdvancedGroup({ activeKey, children }: { activeKey: string; children: ReactNode }) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const showing = ADVANCED_PAGES.has(activeKey)
  const expanded = open || showing
  return (
    <>
      <button
        type="button"
        aria-expanded={expanded}
        // Not folded away while one of its pages shows.
        onClick={() => !showing && setOpen(!open)}
        className="flex min-h-9 items-center gap-2.5 rounded-xl border border-transparent px-3 py-2 text-xs font-semibold text-secondary transition-colors cursor-pointer text-left hover:text-primary hover:bg-hover/80"
      >
        <Wrench size={15} className="shrink-0" />
        <span className="flex-1 truncate">{t('settings.sections.advanced')}</span>
        <ChevronRight size={14} className={`shrink-0 transition-transform ${expanded ? 'rotate-90' : ''}`} />
      </button>
      {expanded && <div className="flex flex-col gap-1 pl-3">{children}</div>}
    </>
  )
}

/** One kind of account in the nav rail, and adding one. */
function NavGroup({
  label,
  onAdd,
  emptyLabel,
  children,
}: {
  label: string
  onAdd?: () => void
  emptyLabel: string
  children: ReactNode[]
}) {
  const { t } = useTranslation()
  return (
    <>
      <div className="mt-5 mb-1.5 flex min-h-6 items-center justify-between px-3">
        <span className="text-[0.6875rem] font-semibold text-secondary">{label}</span>
        {onAdd && (
          <button
            onClick={onAdd}
            title={t('accounts.actions.addAccount')}
            className="flex h-6 w-6 items-center justify-center rounded-lg text-secondary hover:text-accent hover:bg-accent/10 cursor-pointer transition-colors"
          >
            <Plus size={13} />
          </button>
        )}
      </div>
      {children.length === 0 ? (
        <p className="px-3 py-1 text-[0.65625rem] text-secondary font-medium">{emptyLabel}</p>
      ) : (
        children
      )}
    </>
  )
}

function AccountGroup({
  accounts,
  activeKey,
  onSelect,
  ...group
}: {
  label: string
  accounts: Account[]
  activeKey: string
  onSelect: (id: string) => void
  onAdd?: () => void
  emptyLabel: string
}) {
  const { t } = useTranslation()
  return (
    <NavGroup {...group}>
      {accounts.map((account) => {
        const { displayName, avatarName, subtitle } = accountMeta(account, t)
        return (
          <NavItem
            key={account.id}
            active={activeKey === account.id}
            onClick={() => onSelect(account.id)}
            title={subtitle}
          >
            <AccountNavAvatar account={account} name={avatarName} />
            <span className="truncate">{displayName}</span>
          </NavItem>
        )
      })}
    </NavGroup>
  )
}

function ChatAccountNavItem({
  account,
  active,
  onClick,
}: {
  account: ChatAccount
  active: boolean
  onClick: () => void
}) {
  const problem = account.signed_out || !!account.problem
  const Status =
    problem || canCompare(account) ? CircleAlert : account.paused ? Pause : account.muted ? BellOff : undefined
  return (
    <NavItem active={active} onClick={onClick} title={`${account.name} (${serviceName(account.service)})`}>
      <span className="relative shrink-0">
        <span className={account.paused ? 'grayscale opacity-40' : ''}>
          <Avatar name={account.name} src={account.avatar ? mediaUrl(account.avatar) : undefined} size={20} />
        </span>
        {/* The same name is often on several services. */}
        <span className="absolute -right-1 -bottom-1 rounded-full ring-2 ring-raised">
          <ServiceIcon service={account.service} size={11} />
        </span>
      </span>
      <span className="min-w-0 flex-1 truncate">{account.name}</span>
      {Status && (
        <Status size={13} aria-hidden className={`shrink-0 ${problem ? 'text-rose-500' : 'text-secondary'}`} />
      )}
    </NavItem>
  )
}

function AccountNavAvatar({ account, name }: { account: Account; name: string }) {
  const isPaused = account.paused ?? false
  const isMuted = account.muted ?? false

  return (
    <span className="relative shrink-0">
      <AccountAvatar
        accountId={account.id}
        name={name}
        src={account.avatar_url}
        size={20}
        className={`!rounded-md transition-all ${isPaused ? 'grayscale opacity-40' : ''}`}
      />
      {(isPaused || isMuted) && (
        <span className="absolute -bottom-1 -right-1 flex h-3.5 w-3.5 items-center justify-center rounded-full bg-black/60 text-white/80 ring-2 ring-raised">
          {isPaused ? <Pause size={7} className="fill-current" /> : <BellOff size={7} />}
        </span>
      )}
    </span>
  )
}

function BoardGroup({
  boards,
  activeKey,
  onSelect,
}: {
  boards: KanbanBoard[]
  activeKey: string
  onSelect: (id: string) => void
}) {
  const { t } = useTranslation()
  return (
    <>
      <div className="mt-5 mb-1.5 flex items-center justify-between px-3">
        <span className="text-[0.6875rem] font-semibold text-secondary">{t('settings.sections.kanbanBoards')}</span>
        <button
          onClick={() => onSelect(createKanbanBoard())}
          title={t('kanban.actions.addBoard')}
          className="flex h-6 w-6 items-center justify-center rounded-lg text-secondary hover:text-accent hover:bg-accent/10 cursor-pointer transition-colors"
        >
          <Plus size={13} />
        </button>
      </div>
      {boards.length === 0 ? (
        <p className="px-3 py-1 text-[0.65625rem] text-secondary font-medium">{t('settings.sections.noBoards')}</p>
      ) : (
        boards.map((board) => (
          <NavItem key={board.id} active={activeKey === board.id} onClick={() => onSelect(board.id)}>
            {board.avatarUrl ? (
              <img src={board.avatarUrl} alt="" className="h-5 w-5 shrink-0 rounded-md object-cover" />
            ) : (
              <span className="flex h-5 w-5 shrink-0 items-center justify-center rounded-md bg-accent/10 text-accent">
                <Columns3 size={12} />
              </span>
            )}
            <span className="truncate">{board.name}</span>
          </NavItem>
        ))
      )}
    </>
  )
}
