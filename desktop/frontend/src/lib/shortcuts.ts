// Global keyboard shortcuts. The defaults live here as a small static table;
// users can rebind any of them from the shortcuts dialog, and those overrides
// are persisted in settings (`shortcut_overrides`) and pushed back in here via
// setShortcutOverrides. `mod` is ⌘ on macOS and Ctrl elsewhere — the
// platform-native "command" modifier.

import { isMacPlatform } from './platform'

export const RAIL_SHORTCUT_IDS = [
  'view.rail1',
  'view.rail2',
  'view.rail3',
  'view.rail4',
  'view.rail5',
  'view.rail6',
  'view.rail7',
  'view.rail8',
  'view.rail9',
] as const

export type RailShortcutId = (typeof RAIL_SHORTCUT_IDS)[number]

export type ShortcutId =
  | 'palette.open'
  | 'eml.open'
  | 'compose.new'
  | 'settings.open'
  | 'mail.sync'
  | 'view.toggle'
  | 'search.thread'
  | 'search.global'
  | 'compose.replyFull'
  | 'shortcuts.help'
  | 'tab.close'
  | 'thread.next'
  | 'thread.prev'
  | 'message.pageDown'
  | 'message.pageUp'
  | 'thread.archive'
  | 'thread.star'
  | 'thread.unread'
  | 'thread.delete'
  | 'thread.details'
  | 'thread.viewMode'
  | 'reply.focus'
  | 'reply.all'
  | 'app.quit'
  | 'compose.link'
  | RailShortcutId

/** Shortcuts that act only inside a message body being written. They live in a
 * scope of their own: the global table never matches them, and a chord can be
 * both one of these and a global shortcut (⌘/Ctrl+K adds a link while writing
 * and opens the command palette everywhere else). The body's own key handler
 * matches them, with matchComposerShortcut, and keeps the keystroke from the
 * global one. */
export const COMPOSER_SHORTCUT_IDS = ['compose.link'] as const

export type ComposerShortcutId = (typeof COMPOSER_SHORTCUT_IDS)[number]

export function isComposerShortcut(id: ShortcutId): id is ComposerShortcutId {
  return (COMPOSER_SHORTCUT_IDS as readonly ShortcutId[]).includes(id)
}

/** True for a single-key keystroke (no ⌘/Ctrl/Alt). The shortcuts these fire
 * only run when the user isn't typing and no modal is open — so they don't
 * hijack text entry. Judged from the keystroke rather than the shortcut's bound
 * chord, which an alias (see SHORTCUT_ALIASES) doesn't share. */
export function isBareKeystroke(event: KeyboardEvent): boolean {
  return !(isMac ? event.metaKey : event.ctrlKey) && !event.altKey
}

/** Is the user currently typing into a field? Bare single-key shortcuts must
 * stand down so they don't clobber text entry. */
export function isTyping(target: EventTarget | null): boolean {
  const el = target as HTMLElement | null
  if (!el) return false
  return el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.isContentEditable
}

/** Space presses a focused button and toggles a focused checkbox; paging the
 * message must not take that away. A thread row is the exception: pressing it
 * again only reselects the thread whose message would be paged — unless bulk
 * selection is on, where pressing it toggles the row. */
export function spaceActivatesTarget(key: string, target: EventTarget | null): boolean {
  if (key !== ' ') return false
  const control = (target as Element | null)?.closest?.(
    'button, a[href], select, summary, [role="button"], [role="checkbox"], [role="radio"], [role="switch"], [role="tab"], [role="menuitem"], [role="option"]',
  )
  if (!control) return false
  return !control.hasAttribute('data-thread-row') || control.hasAttribute('data-bulk-selectable')
}

export type Chord = {
  mod?: boolean
  shift?: boolean
  alt?: boolean
  key: string
}

/** User rebindings, keyed by shortcut id. Missing ids use the default chord. */
export type ShortcutOverrides = Partial<Record<ShortcutId, Chord>>

export const DEFAULT_SHORTCUTS: Record<ShortcutId, Chord> = {
  'palette.open': { mod: true, key: 'k' },
  'eml.open': { mod: true, key: 'o' },
  'compose.new': { mod: true, key: 'n' },
  'settings.open': { mod: true, key: ',' },
  'mail.sync': { mod: true, shift: true, key: 'r' },
  'view.toggle': { mod: true, shift: true, key: 'v' },
  'view.rail1': { mod: true, key: '1' },
  'view.rail2': { mod: true, key: '2' },
  'view.rail3': { mod: true, key: '3' },
  'view.rail4': { mod: true, key: '4' },
  'view.rail5': { mod: true, key: '5' },
  'view.rail6': { mod: true, key: '6' },
  'view.rail7': { mod: true, key: '7' },
  'view.rail8': { mod: true, key: '8' },
  'view.rail9': { mod: true, key: '9' },
  // VSCode-style: find in current thread / find across all messages.
  'search.thread': { mod: true, key: 'f' },
  'search.global': { mod: true, shift: true, key: 'f' },
  // Expand the current thread's quick reply into the full-window editor.
  'compose.replyFull': { mod: true, key: 'e' },
  // ⌘/Ctrl+? — "?" already implies Shift on most layouts.
  'shortcuts.help': { mod: true, shift: true, key: '?' },
  'tab.close': { mod: true, key: 'w' },
  // Linux/Windows only: Ctrl+Q acts like the close button (hides to the tray
  // with close-to-tray on). macOS keeps its native ⌘Q.
  'app.quit': { mod: true, key: 'q' },
  // Gmail-style single-key thread shortcuts (only when not typing).
  'thread.next': { key: 'j' },
  'thread.prev': { key: 'k' },
  // Page through the open message, as Space does in a browser. The arrow keys
  // stay on the thread list.
  'message.pageDown': { key: ' ' },
  'message.pageUp': { shift: true, key: ' ' },
  'thread.archive': { key: 'e' },
  'thread.star': { key: 's' },
  'thread.unread': { key: 'u' },
  'thread.delete': { shift: true, key: '#' },
  'thread.details': { key: 'i' },
  // H for HTML: switches the open conversation between HTML and plain text.
  'thread.viewMode': { key: 'h' },
  'reply.focus': { key: 'r' },
  // A for Reply all, as in Gmail: the full editor, addressed to everyone.
  'reply.all': { key: 'a' },
  // While writing, as in Slack and Gmail. Elsewhere ⌘/Ctrl+K stays the palette.
  'compose.link': { mod: true, key: 'k' },
}

export const SHORTCUT_IDS = Object.keys(DEFAULT_SHORTCUTS) as ShortcutId[]

const GLOBAL_SHORTCUT_IDS = SHORTCUT_IDS.filter((id) => !isComposerShortcut(id))

// Live overrides. states/settings owns the persisted copy and pushes it here on
// hydrate and on every edit; keeping the mirror local means this module stays
// free of state imports (and testable without the settings/bridge stack).
let overrides: ShortcutOverrides = {}

/** Replace the active rebindings. Called by states/settings. */
export function setShortcutOverrides(next: ShortcutOverrides) {
  const same = JSON.stringify(next) === JSON.stringify(overrides)
  overrides = next
  if (same) return
  shortcutListeners.forEach((listener) => listener())
}

// Shortcuts that would do nothing right now (⌘/Ctrl+W with no tab open), whose
// keys the browser or the system then gets. The switch in AppHotkeys finds that
// out as it runs; a mail's frame has to know before it.
let idle: readonly IdleKey[] = []

/** 'arrows': bare Up/Down, which step through the open message. */
export type IdleKey = ShortcutId | 'arrows'

export function setIdleShortcuts(ids: readonly IdleKey[]) {
  if (ids.join() === idle.join()) return
  idle = ids
  shortcutListeners.forEach((listener) => listener())
}

// Shortcuts this window answers at their default chord, whatever they are rebound to.
let fixed: readonly ShortcutId[] = []

/** For a window that answers only `ids`, and `fixedIds` at their default chords:
 *  every other key is the browser's. */
export function setWindowShortcuts(ids: readonly ShortcutId[], fixedIds: readonly ShortcutId[]) {
  fixed = fixedIds
  setIdleShortcuts(['arrows', ...SHORTCUT_IDS.filter((id) => !ids.includes(id) && !fixedIds.includes(id))])
}

export function shortcutIsIdle(id: IdleKey): boolean {
  return idle.includes(id)
}

/** What a mail's frame needs to tell shortcuts as the app does. */
export function shortcutState(): { overrides: ShortcutOverrides; idle: IdleKey[] } {
  const bound = { ...overrides }
  for (const id of fixed) {
    delete bound[id]
    // Nor does whatever was bound to that chord since get it here.
    for (const other of SHORTCUT_IDS) {
      const chord = bound[other]
      if (chord && chordEquals(chord, DEFAULT_SHORTCUTS[id])) delete bound[other]
    }
  }
  return { overrides: bound, idle: [...idle] }
}

const shortcutListeners = new Set<() => void>()

export function onShortcutsChanged(listener: () => void): () => void {
  shortcutListeners.add(listener)
  return () => void shortcutListeners.delete(listener)
}

/** The chord currently bound to a shortcut: the user's override, else the default. */
export function shortcutChord(id: ShortcutId): Chord {
  return overrides[id] ?? DEFAULT_SHORTCUTS[id]
}

/** Whether a shortcut is rebound (so the UI can offer to reset just that row). */
export function isShortcutCustomized(id: ShortcutId): boolean {
  return !!overrides[id]
}

export function chordEquals(a: Chord, b: Chord): boolean {
  return (
    !!a.mod === !!b.mod && !!a.shift === !!b.shift && !!a.alt === !!b.alt && a.key.toLowerCase() === b.key.toLowerCase()
  )
}

// Keys that can't stand alone as a binding: bare modifiers produce a keydown of
// their own, Escape cancels the recorder, and Tab has to keep moving focus.
const UNBINDABLE_KEYS = new Set(['Shift', 'Control', 'Alt', 'Meta', 'CapsLock', 'Dead', 'Escape', 'Tab'])

/**
 * The chord a keydown represents, for the rebinding recorder. Returns null for
 * keystrokes that can't be bound — a lone modifier, Escape/Tab, or the "other"
 * command key (⌃ on macOS, ⌘ elsewhere), which chords here never use.
 */
export function chordFromEvent(event: KeyboardEvent): Chord | null {
  if (UNBINDABLE_KEYS.has(event.key)) return null
  const otherMod = isMac ? event.ctrlKey : event.metaKey
  if (otherMod) return null

  const chord: Chord = { key: event.key.length === 1 ? event.key.toLowerCase() : event.key }
  if (isMac ? event.metaKey : event.ctrlKey) chord.mod = true
  if (event.shiftKey) chord.shift = true
  if (event.altKey) chord.alt = true
  return chord
}

/** The shortcut already using this chord, if any — so a rebind can warn first.
 * Only shortcuts of the same scope (global, or while writing) can conflict. */
export function shortcutConflict(id: ShortcutId, chord: Chord): ShortcutId | null {
  for (const other of SHORTCUT_IDS) {
    if (other === id || isComposerShortcut(other) !== isComposerShortcut(id)) continue
    if (chordEquals(shortcutChord(other), chord)) return other
  }
  return null
}

/**
 * Coerce persisted overrides into the canonical shape, dropping unknown ids and
 * malformed chords. Returns null for anything unrecognizable so hydration
 * leaves the current value alone.
 */
export function sanitizeShortcutOverrides(raw: unknown): ShortcutOverrides | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null
  const out: ShortcutOverrides = {}
  for (const [id, value] of Object.entries(raw as Record<string, unknown>)) {
    if (!(id in DEFAULT_SHORTCUTS)) continue
    if (!value || typeof value !== 'object' || Array.isArray(value)) continue
    const chord = value as Record<string, unknown>
    if (typeof chord.key !== 'string' || !chord.key || UNBINDABLE_KEYS.has(chord.key)) continue
    const next: Chord = { key: chord.key }
    if (chord.mod === true) next.mod = true
    if (chord.shift === true) next.shift = true
    if (chord.alt === true) next.alt = true
    if (!chordBindable(id as ShortcutId, next)) continue
    // A rebinding that matches the default is redundant; drop it so the row
    // doesn't read as customized.
    if (chordEquals(next, DEFAULT_SHORTCUTS[id as ShortcutId])) continue
    out[id as ShortcutId] = next
  }
  return out
}

/** Human-readable name for each shortcut, shown in the help overlay. */
export const SHORTCUT_LABELS: Record<ShortcutId, string> = {
  'palette.open': 'Command palette',
  'eml.open': 'Open EML file…',
  'shortcuts.help': 'Keyboard shortcuts',
  'settings.open': 'Open settings',
  'compose.new': 'Compose new message',
  'compose.replyFull': 'Reply in full editor',
  'reply.focus': 'Reply (focus quick reply)',
  'reply.all': 'Reply all (in full editor)',
  'mail.sync': 'Sync mailbox',
  'search.thread': 'Search current thread',
  'search.global': 'Search all messages',
  'view.toggle': 'Toggle Mail / Kanban board',
  'view.rail1': 'Go to side navigation item 1',
  'view.rail2': 'Go to side navigation item 2',
  'view.rail3': 'Go to side navigation item 3',
  'view.rail4': 'Go to side navigation item 4',
  'view.rail5': 'Go to side navigation item 5',
  'view.rail6': 'Go to side navigation item 6',
  'view.rail7': 'Go to side navigation item 7',
  'view.rail8': 'Go to side navigation item 8',
  'view.rail9': 'Go to side navigation item 9',
  'tab.close': 'Close tab',
  'thread.next': 'Next thread',
  'thread.prev': 'Previous thread',
  'message.pageDown': 'Scroll message down',
  'message.pageUp': 'Scroll message up',
  'thread.archive': 'Archive thread',
  'thread.star': 'Toggle star',
  'thread.unread': 'Mark unread',
  'thread.delete': 'Delete thread',
  'thread.details': 'Toggle details sidebar',
  'thread.viewMode': 'Toggle HTML / plain text',
  'app.quit': 'Quit Meron',
  'compose.link': 'Add / edit link',
}

export const isMac = isMacPlatform(navigator.userAgent, navigator.platform ?? '')

/** Grouping for the help overlay, in display order. */
export const SHORTCUT_GROUPS: { title: string; ids: ShortcutId[] }[] = [
  {
    title: 'General',
    // No quit row on macOS: the native ⌘Q owns that chord, so a rebind would do nothing.
    ids: ['palette.open', 'eml.open', 'shortcuts.help', 'settings.open', ...(isMac ? [] : (['app.quit'] as const))],
  },
  {
    title: 'Threads',
    ids: [
      'thread.next',
      'thread.prev',
      'message.pageDown',
      'message.pageUp',
      'thread.archive',
      'thread.star',
      'thread.unread',
      'thread.delete',
      'thread.details',
      'thread.viewMode',
    ],
  },
  {
    title: 'Mail',
    ids: [
      'compose.new',
      'reply.focus',
      'reply.all',
      'compose.replyFull',
      'mail.sync',
      'search.thread',
      'search.global',
    ],
  },
  { title: 'Writing', ids: [...COMPOSER_SHORTCUT_IDS] },
  { title: 'View', ids: ['view.toggle', 'tab.close'] },
  // Every rail slot gets a row, so all nine are visible and rebindable.
  { title: 'Side navigation', ids: [...RAIL_SHORTCUT_IDS] },
]

/** Identify which shortcut, if any, a keydown event matches. Returns null when
 * nothing matches so callers can let the event through. */
export function matchShortcut(event: KeyboardEvent): ShortcutId | null {
  // The "other" command key must be up, so ⌃K on macOS doesn't fire ⌘K.
  const otherMod = isMac ? event.ctrlKey : event.metaKey
  if (otherMod) return null

  return shortcutForChord(eventChord(event))
}

function eventChord(event: KeyboardEvent): Chord {
  return {
    key: event.key,
    mod: isMac ? event.metaKey : event.ctrlKey,
    shift: event.shiftKey,
    alt: event.altKey,
  }
}

/** Whether a chord can be bound to a shortcut: one used while writing needs
 * ⌘/Ctrl, so it can never take a typed character (Option types them on a Mac),
 * and keeps off the send chord. */
export function chordBindable(id: ShortcutId, chord: Chord): boolean {
  if (!isComposerShortcut(id)) return true
  // ⌘/Ctrl+Enter sends (or may, by the send setting) from the same body.
  return !!chord.mod && chord.key !== 'Enter'
}

/** The writing shortcut a keydown in a message body matches, if any. Only
 * chords with ⌘/Ctrl count (see chordBindable), and not while an IME is
 * composing. */
export function matchComposerShortcut(event: KeyboardEvent): ComposerShortcutId | null {
  if (event.isComposing || (isMac ? event.ctrlKey : event.metaKey)) return null
  const chord = eventChord(event)
  if (!chord.mod) return null
  return COMPOSER_SHORTCUT_IDS.find((id) => chordEquals(shortcutChord(id), chord)) ?? null
}

/** Same lookup for a chord reconstructed by hand — e.g. a keystroke forwarded
 * out of a message iframe, which arrives as data rather than a KeyboardEvent. */
export function shortcutForChord(chord: Chord): ShortcutId | null {
  // User rebindings first, so a newly added default can't take over a chord the
  // user already claimed for another shortcut.
  for (const id of GLOBAL_SHORTCUT_IDS) {
    const override = overrides[id]
    if (override && chordEquals(override, chord)) return id
  }
  for (const id of GLOBAL_SHORTCUT_IDS) {
    if (!overrides[id] && chordEquals(DEFAULT_SHORTCUTS[id], chord)) return id
  }
  for (const [id, alias] of SHORTCUT_ALIASES) {
    if (chordEquals(alias, chord)) return id
  }
  return null
}

// Fixed secondary chords, matched only when no bound shortcut claims the
// keystroke — so a user rebinding onto one still wins. ⌘/Ctrl+Shift+K opens
// the palette too, for muscle memory from apps that use it. Alt+↑/↓ step
// threads for those who don't know J/K, and keep working while the plain arrows
// scroll a focused message.
const SHORTCUT_ALIASES: [ShortcutId, Chord][] = [
  ['palette.open', { mod: true, shift: true, key: 'k' }],
  ['thread.next', { alt: true, key: 'ArrowDown' }],
  ['thread.prev', { alt: true, key: 'ArrowUp' }],
]

/** Keys that delete the selected thread while keyboard focus is in the thread
 * list: ⌫ on a Mac keyboard (which sends Backspace) and Delete/⌦ elsewhere.
 * Kept apart from SHORTCUT_ALIASES on purpose: an alias fires anywhere bare
 * shortcuts do, but these are destructive, and Backspace in particular gets
 * pressed out of habit just after typing, so AppHotkeys only honours them with
 * focus in the list. A user binding onto one of them still wins. */
export const THREAD_LIST_DELETE_KEYS = ['Backspace', 'Delete'] as const

export function isThreadListDeleteKey(key: string): boolean {
  return (THREAD_LIST_DELETE_KEYS as readonly string[]).includes(key)
}

/** Arrow keys move the caret in a text field, so shortcuts on them stand down
 * while typing, even with Alt held, like the single-key ones. */
export function isArrowKey(key: string): boolean {
  return key === 'ArrowUp' || key === 'ArrowDown' || key === 'ArrowLeft' || key === 'ArrowRight'
}

/** The effective action occupying this binding, if a user override shadows it. */
export function shortcutBindingConflict(id: ShortcutId): ShortcutId | null {
  if (isComposerShortcut(id)) {
    const chord = shortcutChord(id)
    const winner = COMPOSER_SHORTCUT_IDS.find((other) => chordEquals(shortcutChord(other), chord))
    return winner && winner !== id ? winner : null
  }
  const winner = shortcutForChord(shortcutChord(id))
  return winner && winner !== id ? winner : null
}

/** Render a shortcut as display parts, e.g. ["⌘", "K"] or ["Ctrl", "Shift", "R"]. */
export function formatShortcut(id: ShortcutId): string[] {
  return shortcutBindingConflict(id) ? [] : formatChord(shortcutChord(id))
}

/** A shortcut's fixed secondary chords, as display parts. Leaves out any a user
 * binding has taken over, since those no longer reach this shortcut. */
export function formatShortcutAliases(id: ShortcutId): string[][] {
  const aliases = SHORTCUT_ALIASES.filter(([aliasId, chord]) => aliasId === id && shortcutForChord(chord) === id).map(
    ([, chord]) => formatChord(chord),
  )
  if (id !== 'thread.delete') return aliases
  // The thread-list delete keys, unless a user binding has claimed one. Only
  // the platform's own key is listed: ⌫ on a Mac, Delete elsewhere.
  const key = isMac ? 'Backspace' : 'Delete'
  if (!shortcutForChord({ key })) aliases.unshift(formatChord({ key }))
  return aliases
}

const KEY_GLYPHS: Record<string, string> = {
  ArrowUp: '↑',
  ArrowDown: '↓',
  ArrowLeft: '←',
  ArrowRight: '→',
  ...(isMac ? { Backspace: '⌫', Delete: '⌦' } : {}),
}

function formatChord(chord: Chord): string[] {
  const parts: string[] = []
  if (chord.mod) parts.push(isMac ? '⌘' : 'Ctrl')
  if (chord.alt) parts.push(isMac ? '⌥' : 'Alt')
  // "?" and "#" already carry Shift on most layouts, so don't double it up.
  if (chord.shift && chord.key !== '?' && chord.key !== '#') {
    parts.push(isMac ? '⇧' : 'Shift')
  }
  // Space's KeyboardEvent.key is " ", which would render as an empty badge.
  if (chord.key === ' ') parts.push('Space')
  else if (KEY_GLYPHS[chord.key]) parts.push(KEY_GLYPHS[chord.key])
  else parts.push(chord.key.length === 1 ? chord.key.toUpperCase() : chord.key)
  return parts
}
