import { errorDetails, plainError } from '../lib/errors'
import { sanitizeCustomViews, viewAccountId } from '../lib/customViews'
import { threadWindowSession } from '../lib/windowSession'
import { observable } from '@legendapp/state'
import type { Account, SystemCheck } from '../types'
import { invoke } from '../lib/bridge'
import { persistedField } from '../lib/sessionPref'

// Mostly ephemeral UI state: selections, view chrome, transient flags, and the
// one-time system check, reset every launch. A small subset — the last
// navigation (account / folder / filter) — is session state that's persisted
// here and restored at boot (see the bottom of this file). Server data lives in
// the domain state modules; user preferences live in states/settings.

export type FilterMode = 'all' | 'unread' | 'starred'

export const isFilterMode = (value: unknown): value is FilterMode =>
  value === 'all' || value === 'unread' || value === 'starred'

export type SearchScope = 'folder' | 'all'

export const isSearchScope = (value: unknown): value is SearchScope => value === 'folder' || value === 'all'
export type SetupMode = 'gmail' | 'outlook' | 'custom' | 'rss'
export type MobilePane = 'threads' | 'conversation'
export type ToastTone = 'success' | 'error'
// Where the toast floats: centred on the window, or over the Tasks panel for
// the panel's own actions, so the Undo appears beside what it would undo.
export type ToastPlacement = 'app' | 'tasks'
// `name` labels the dialog and may be a placeholder; `title` is the name the
// feed is actually listed under, which the rename field edits.
export type EditFeed = {
  threadId: string
  name: string
  title?: string
  url?: string
  /** The folder the feed is filed in; empty for none. */
  folder?: string
}
export type ConfirmTone = 'default' | 'danger'
export type ConfirmState = {
  id: string
  title: string
  message: string
  confirmLabel: string
  cancelLabel: string
  tone: ConfirmTone
  /** A text field the dialog asks for, for `promptText`. */
  input?: { value: string; placeholder?: string }
  /** A second way to go on, beside confirming, for `chooseAction`. */
  alternateLabel?: string
}

export type BulkSelectionSurface = 'thread-list' | 'kanban'
export type BulkSelectionKind = 'mail' | 'feed'
export type BulkSelectionItem = {
  key: string
  groupKey: string
  threadId: string
  accountId: string
  folderId: string
  surface: BulkSelectionSurface
  kind: BulkSelectionKind
  unread: boolean
  starred: boolean
  draft: boolean
  trash: boolean
}

export const ui$ = observable({
  // Backend/system check, loaded once at boot.
  system: null as SystemCheck | null,
  // Current view selection.
  selectedAccount: '',
  selectedFolder: 'inbox',
  selectedThread: '',
  bulkSelection: {} as Record<string, BulkSelectionItem>,
  bulkAnchorKey: '',
  query: '',
  searchScope: 'all' as SearchScope,
  filterMode: 'all' as FilterMode,
  /** Keep only threads with attachments. Independent of `filterMode`, so it
   * combines with unread and starred. */
  attachmentsOnly: false,
  // Modals / panels.
  setupOpen: false,
  setupMode: 'gmail' as SetupMode,
  reconnectAccountId: '',
  googleCalendarSetupEmail: '',
  caldavSetup: null as { email: string; server: string } | null,
  settingsOpen: false,
  aboutOpen: false,
  changelogOpen: false,
  // The Settings page last selected: an account, board, or section id ("" =
  // General). Survives closing the dialog so it reopens there.
  accountSettingsId: '',
  // Title of a settings row to scroll to, highlight, and focus once the
  // Settings dialog shows its page ("" = none). Set by openSettingsAt; the
  // dialog clears it after revealing the row.
  settingsReveal: '',
  addFeedAccount: '',
  /** The folder a feed added in that dialog is filed in; empty for none. */
  addFeedFolder: '',
  editFeed: null as EditFeed | null,
  /** The threads whose tags the tag dialog edits; it is open while there are any. */
  tagThreadIds: [] as string[],
  // The optional Tasks panel: whether the right-hand panel is showing, and
  // which list it is showing. Unlike a board it does not own the main pane —
  // it sits beside mail or kanban, so both stay visible while you work through
  // a list. Lives here rather than in states/tasks because the panel is app
  // chrome, like the dialogs above it.
  tasksPanelOpen: false,
  activeTaskList: '',
  // The optional calendar, in two shapes. The panel is the everyday one: a
  // small month and the week ahead, in the right-hand slot Tasks also uses (one
  // or the other shows there). The full month view takes the main pane, the way
  // a board does, until an account or a board is opened; the rail has an item
  // for it.
  calendarPanelOpen: false,
  calendarOpen: false,
  // Scheduled mail, from the rail: like the full calendar it takes the main
  // pane, a list and a reader in place of the thread list and conversation.
  scheduledOpen: false,
  // Chats on other services, likewise: the list of them and the open one.
  chatsOpen: false,
  /** Whether the open chat is shown beside a board or a mail list, in the
   *  conversation's place. */
  chatBeside: false,
  contactsOpen: false,
  // Command palette (⌘/Ctrl+K). Ephemeral: open flag, search query, and the
  // highlighted row index.
  paletteOpen: false,
  paletteQuery: '',
  /** The id of the command moved to in the palette; empty for the first. */
  paletteChosen: '',
  // Bumped to ask the ThreadList to focus its "Search messages" box
  // (⌘/Ctrl+Shift+F). A nonce, not a boolean, so repeated presses re-focus even
  // when the value would otherwise be unchanged.
  globalSearchFocus: 0,
  // Keyboard-shortcuts cheat sheet (⌘/Ctrl+?).
  shortcutsOpen: false,
  // Bumped to ask the open conversation's quick-reply box to focus (the "r"
  // shortcut). Nonce, like globalSearchFocus.
  replyFocus: 0,
  // Responsive layout (narrow window) + transient flags.
  mobilePane: 'threads' as MobilePane,
  busy: false,
  toast: '',
  // Counts the toasts: two in a row can say the same.
  toastSeq: 0,
  // Visual tone of the current toast: "success" shows a green check, "error" a
  // red alert. Defaults to success for the common confirmation case.
  toastTone: 'success' as ToastTone,
  // Optional one-shot undo paired with the current toast. Set by reversible
  // actions (archive/star/unread) so an accidental keystroke is recoverable.
  toastUndo: null as null | (() => void),
  // The action button's label when it isn't Undo.
  toastActionLabel: '',
  toastPlacement: 'app' as ToastPlacement,
  confirm: null as ConfirmState | null,
})

let pendingConfirmResolve: ((confirmed: boolean) => void) | null = null

// Open the command palette, resetting the query and selection so it always
// starts fresh at the top.
/** Whether a modal (palette, dialog, confirm) is open. Single-key shortcuts
 * stand down while one is, so its own keys (Enter, letters) work as usual. */
export function modalOpen(): boolean {
  return (
    ui$.paletteOpen.peek() ||
    ui$.shortcutsOpen.peek() ||
    ui$.settingsOpen.peek() ||
    ui$.setupOpen.peek() ||
    !!ui$.addFeedAccount.peek() ||
    !!ui$.editFeed.peek() ||
    ui$.tagThreadIds.peek().length > 0 ||
    !!ui$.confirm.peek()
  )
}

export function openCommandPalette() {
  ui$.paletteQuery.set('')
  ui$.paletteChosen.set('')
  ui$.paletteOpen.set(true)
}

export function closeCommandPalette() {
  ui$.paletteOpen.set(false)
}

// Open Settings on a page ("general" or a page id) and reveal the row titled
// `rowTitle` there, as rendered (already translated).
export function openSettingsAt(page: string, rowTitle: string) {
  ui$.accountSettingsId.set(page === 'general' ? '' : page)
  ui$.settingsReveal.set(rowTitle)
  ui$.settingsOpen.set(true)
}

// Ask the open search box (thread list or kanban board) to focus and select.
export function focusGlobalSearch() {
  ui$.globalSearchFocus.set(ui$.globalSearchFocus.peek() + 1)
}

let toastTimer: ReturnType<typeof setTimeout> | undefined

export function dismissToast() {
  clearTimeout(toastTimer)
  toastTimer = undefined
  ui$.toast.set('')
  ui$.toastUndo.set(null)
}

/** Make way for mail, a board or a composer in the main pane, which the full
 * calendar, Scheduled and chats each stand in for while open. With `keepCurrent` it goes in a tab, and a
 * chat in Current stays there. */
export function leaveMainViews({ keepCurrent = false } = {}) {
  ui$.calendarOpen.set(false)
  ui$.scheduledOpen.set(false)
  ui$.chatsOpen.set(false)
  if (!keepCurrent) ui$.chatBeside.set(false)
}

// Success confirmations last ~2.2s; errors stay until dismissed or replaced.
// An explicit duration overrides this default; 0 disables automatic dismissal.
export function showToast(
  msg: string,
  tone: ToastTone = 'success',
  duration = tone === 'error' ? 0 : 2200,
  placement: ToastPlacement = 'app',
) {
  // Raw engine text; a message that already says what failed is left alone.
  if (tone === 'error' && !errorDetails(msg) && /^(?:sidecar|dns lookup|tcp connect)\b/.test(msg)) msg = plainError(msg)
  clearTimeout(toastTimer)
  ui$.toastUndo.set(null)
  ui$.toastPlacement.set(placement)
  ui$.toastTone.set(tone)
  ui$.toastSeq.set((seq) => seq + 1)
  ui$.toast.set(msg)
  if (duration === 0) return
  toastTimer = setTimeout(() => {
    if (ui$.toast.get() === msg) {
      dismissToast()
    }
  }, duration)
}

/** How long an undo toast stays up. */
export const UNDO_TOAST_MS = 5000

// Like showToast but pairs the message with an Undo affordance. Given a longer
// window since the whole point is to catch an accidental action.
export function showUndoToast(msg: string, undo: () => void, placement: ToastPlacement = 'app', actionLabel = '') {
  clearTimeout(toastTimer)
  ui$.toastActionLabel.set(actionLabel)
  ui$.toastTone.set('success')
  ui$.toastPlacement.set(placement)
  ui$.toast.set(msg)
  // Cleared first: over a function already there, the observable would store
  // the updater itself, leaving a button that does nothing.
  ui$.toastUndo.set(null)
  ui$.toastUndo.set(() => undo)
  toastTimer = setTimeout(() => {
    if (ui$.toast.get() === msg) {
      dismissToast()
    }
  }, UNDO_TOAST_MS)
}

// Run the pending undo (if any) and dismiss the toast.
export function runToastUndo() {
  const undo = ui$.toastUndo.peek() as (() => void) | null
  dismissToast()
  undo?.()
}

export function confirmAction(
  options:
    | string
    | {
        title?: string
        message: string
        confirmLabel?: string
        cancelLabel?: string
        tone?: ConfirmTone
        input?: ConfirmState['input']
        alternateLabel?: string
      },
): Promise<boolean> {
  const next = typeof options === 'string' ? { message: options } : options

  pendingConfirmResolve?.(false)

  ui$.confirm.set({
    id: `${Date.now()}-${Math.random().toString(36).slice(2)}`,
    title: next.title ?? 'Confirm action',
    message: next.message,
    confirmLabel: next.confirmLabel ?? 'Confirm',
    cancelLabel: next.cancelLabel ?? 'Cancel',
    tone: next.tone ?? 'default',
    input: next.input,
    alternateLabel: next.alternateLabel,
  })

  return new Promise((resolve) => {
    pendingConfirmResolve = resolve
  })
}

// The text a prompt's field held when it was settled, for `promptText`.
let settledInput = ''
// Whether it was settled by its alternate button, for `chooseAction`.
let settledAlternate = false

export function settleConfirm(confirmed: boolean, alternate = false) {
  const resolve = pendingConfirmResolve
  pendingConfirmResolve = null
  settledInput = ui$.confirm.peek()?.input?.value ?? ''
  settledAlternate = alternate
  ui$.confirm.set(null)
  resolve?.(confirmed)
}

/** Ask for a line of text in the confirm dialog. Resolves with what was typed,
 *  or null when cancelled. */
export async function promptText(options: {
  title: string
  message?: string
  value?: string
  placeholder?: string
  confirmLabel?: string
  cancelLabel?: string
}): Promise<string | null> {
  const { value = '', placeholder, message = '', ...rest } = options
  const confirmed = await confirmAction({ ...rest, message, input: { value, placeholder } })
  return confirmed ? settledInput : null
}

/** Ask which of two ways to go on, or neither: resolves with `confirm` or
 *  `alternate` for the button pressed, or null when cancelled. */
export async function chooseAction(options: {
  title: string
  message: string
  confirmLabel: string
  alternateLabel: string
  cancelLabel?: string
  tone?: ConfirmTone
}): Promise<'confirm' | 'alternate' | null> {
  const confirmed = await confirmAction(options)
  return confirmed ? (settledAlternate ? 'alternate' : 'confirm') : null
}

export function isWailsDesktopRuntime() {
  return Boolean((window as any).go?.main?.App?.Invoke)
}

export function selectedBulkItems(): BulkSelectionItem[] {
  return Object.values(ui$.bulkSelection.peek())
}

// Every plain card or row click calls this. Writing a fresh {} over an empty
// selection still notifies, which re-rendered every Kanban column per click.
export function clearBulkSelection() {
  if (Object.keys(ui$.bulkSelection.peek()).length > 0) ui$.bulkSelection.set({})
  ui$.bulkAnchorKey.set('')
}

/** Drop the selected rows of threads an action already took care of, so a
 *  retry from the bulk bar only carries the ones left. */
export function deselectBulkThreads(items: BulkSelectionItem[]) {
  const doneThreads = new Set(items.map((item) => item.threadId))
  const doneKeys = new Set(items.map((item) => item.key))
  const current = ui$.bulkSelection.peek()
  const remaining = Object.entries(current).filter(([, item]) => !doneThreads.has(item.threadId))
  if (remaining.length !== Object.keys(current).length) ui$.bulkSelection.set(Object.fromEntries(remaining))
  // Shift-click ranges start from the anchor: when its row is gone (selected
  // or not when the action ran), start them from a row still selected.
  const anchorKey = ui$.bulkAnchorKey.peek()
  const anchor = current[anchorKey]
  if (doneKeys.has(anchorKey) || (anchor && doneThreads.has(anchor.threadId))) {
    ui$.bulkAnchorKey.set(remaining.at(-1)?.[0] ?? '')
  }
}

export function setBulkSelection(items: BulkSelectionItem[], anchorKey = items.at(-1)?.key ?? '') {
  const groupKey = items.find((item) => item.key === anchorKey)?.groupKey ?? items.at(-1)?.groupKey ?? ''
  const scopedItems = groupKey ? items.filter((item) => item.groupKey === groupKey) : items
  ui$.bulkSelection.set(Object.fromEntries(scopedItems.map((item) => [item.key, item])))
  ui$.bulkAnchorKey.set(anchorKey)
}

export function toggleBulkSelection(item: BulkSelectionItem) {
  const existing = selectedBulkItems()
  const sameGroup = existing.length === 0 || existing.every((selected) => selected.groupKey === item.groupKey)
  const current = sameGroup ? { ...ui$.bulkSelection.peek() } : {}
  if (current[item.key]) {
    delete current[item.key]
  } else {
    current[item.key] = item
  }
  ui$.bulkSelection.set(current)
  ui$.bulkAnchorKey.set(item.key)
}

// Focus the open conversation's quick-reply box (the "r" shortcut).
export function focusQuickReply() {
  ui$.replyFocus.set(ui$.replyFocus.peek() + 1)
}

// --- Session persistence: last navigation, restored on the next launch. ---

// The filter is an independent value, so it uses the generic persisted-field
// helper. Account + folder are coupled (a folder only restores under a valid
// account) and depend on the loaded accounts list, so they share one bespoke
// restore below rather than per-field seeding.
const filterSession = persistedField(ui$.filterMode, 'session_filter_mode', (raw) =>
  isFilterMode(raw) ? raw : undefined,
)
const attachmentsSession = persistedField(ui$.attachmentsOnly, 'session_attachments_only', (raw) =>
  typeof raw === 'boolean' ? raw : undefined,
)
const searchScopeSession = persistedField(ui$.searchScope, 'session_search_scope', (raw) =>
  isSearchScope(raw) ? raw : undefined,
)

let restoringNav = false
function persistNav(key: string, value: string) {
  if (restoringNav || threadWindowSession) return
  void invoke('app.prefsSet', { key, value }).catch(() => {})
}

// An open Kanban card retargets `selectedFolder` to the card's own folder while
// the mail view's folder waits (stashed in states/kanban) for the board to
// close. `session_folder` describes where the mail view resumes, so those
// transient card folders are held back from it — see pauseMailFolderPersist.
let mailFolderPersistPaused = false

/** Suspend/resume `session_folder` writes while a board owns the selection. */
export function pauseMailFolderPersist(paused: boolean) {
  mailFolderPersistPaused = paused
}

/** Record the mail view's folder while its own writes are paused. */
export function persistMailFolder(folderId: string) {
  persistNav('session_folder', folderId)
}

ui$.selectedAccount.onChange(({ value }) => persistNav('session_account', value))
ui$.selectedFolder.onChange(({ value }) => {
  if (!mailFolderPersistPaused) persistNav('session_folder', value)
})
ui$.selectedAccount.onChange(() => clearBulkSelection())
ui$.selectedFolder.onChange(() => clearBulkSelection())
ui$.query.onChange(() => clearBulkSelection())
ui$.searchScope.onChange(() => clearBulkSelection())
ui$.filterMode.onChange(() => clearBulkSelection())
ui$.attachmentsOnly.onChange(() => clearBulkSelection())

/** Prefs keys this module owns; boot requests them in its single prefsGet. */
export const UI_SESSION_KEYS = [
  'session_account',
  'session_folder',
  filterSession.key,
  attachmentsSession.key,
  searchScopeSession.key,
]

/**
 * Seed ui$ navigation from the persisted last session. Call once at boot after
 * accounts are loaded. A saved account that no longer exists falls back to the
 * unified inbox; with no accounts at all, selection is cleared.
 */
export function restoreUiSession(prefs: Record<string, unknown>, accounts: Account[]) {
  restoringNav = true
  try {
    if (accounts.length === 0) {
      ui$.selectedAccount.set('')
    } else {
      const saved = prefs['session_account']
      // 'starred' used to be a top-level pseudo-account; it is now a folder of
      // the unified view, so an old saved session lands there instead of on a
      // selection nothing can render.
      const account = saved === 'starred' ? 'unified' : saved
      const valid =
        typeof account === 'string' &&
        (account === 'unified' ||
          (sanitizeCustomViews(prefs['custom_views']) ?? []).some((view) => viewAccountId(view.id) === account) ||
          accounts.some((a) => a.id === account))
      ui$.selectedAccount.set(valid ? (account as string) : 'unified')
      const folder = saved === 'starred' ? 'starred' : prefs['session_folder']
      if (typeof folder === 'string' && folder) ui$.selectedFolder.set(folder)
    }
  } finally {
    restoringNav = false
  }
  filterSession.restore(prefs)
  attachmentsSession.restore(prefs)
  searchScopeSession.restore(prefs)
}
