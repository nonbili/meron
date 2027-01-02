import { sanitizeCustomViews, type CustomView } from '../lib/customViews'
import { threadWindowSession } from '../lib/windowSession'
import { observable } from '@legendapp/state'
import { invoke } from '../lib/bridge'
import { ui$ } from './ui'
import {
  DEFAULT_DARK_ID,
  DEFAULT_LIGHT_ID,
  THEME_TOKEN_KEYS,
  TOKEN_CSS_VAR,
  accentLabelVars,
  builtinTheme,
  defaultThemeId,
  sanitizeCustomThemes,
  sideNavInkColor,
  type Appearance,
  type CustomTheme,
  type ThemeDef,
} from '../lib/themes'
import { toHex } from '../lib/color'
import { parseQuietHours, type QuietRange } from '../lib/quietHours'
import { sanitizeChatWallpaper } from '../lib/wallpapers'
import {
  BASE_ROOT_FONT_SIZE,
  DEFAULT_FONT_SCALE,
  MAX_MESSAGE_FONT_SCALE,
  clampFontScale,
  clampMessageFontScale,
  fontStack,
  sanitizeFontChoice,
  sanitizeFontScale,
} from '../lib/fonts'
import {
  sanitizeShortcutOverrides,
  setShortcutOverrides,
  type Chord,
  type ShortcutId,
  type ShortcutOverrides,
} from '../lib/shortcuts'
import type { Account, ChatWallpaper } from '../types'
import { normalizeI18nLanguage, resolveI18nLanguageFromWebLocale, type SupportedI18nLanguage } from '../lib/i18n'
import {
  DATE_FORMATS,
  FIRST_DAYS_OF_WEEK,
  setDateFormat,
  setFirstDay,
  setSystemDates,
  setSystemHour24,
  setTimeFormat,
  TIME_FORMATS,
  type DateFormat,
  type FirstDayOfWeek,
  type TimeFormat,
} from '../lib/dateLocale'
import { setTrayStyle } from '../lib/trayStyle'
import { DEFAULT_APP_ICON_COLOUR, parseAppIconColour, setAppIcon } from '../lib/appIconStyle'
import {
  ALERT_MINUTES,
  ALL_DAY_ALERT_DAYS,
  DEFAULT_ALERT_MINUTES,
  DEFAULT_ALL_DAY_ALERT_DAYS,
  NO_ALERT,
} from '../lib/eventAlerts'

// Core-persisted user settings map to the `settings` DB table; native tray
// style is loaded separately through tray.getStyle. Each core-backed
// field is one row, keyed by `DB_KEY`. Persistence is centralized here (a single
// root listener) so individual fields never wire up their own save logic.

/** How the quick reply composer sends: bare Enter, or Cmd/Ctrl+Enter. */
export type SendShortcut = 'enter' | 'mod_enter'
/** Seconds an open conversation waits before marking what is on screen read:
 *  0 marks it right away, -1 never marks it automatically. */
export const MARK_AS_READ_CHOICES = [0, 1, 2, 3, 5, -1]

/**
 * How a thread's messages are laid out.
 * 'chat': left/right chat bubbles, every message expanded.
 * 'traditional': full-width stacked messages, collapsed to a one-line summary
 * except the newest and the unread ones (the classic mail-client reading view).
 */
export type ConversationLayout = 'chat' | 'traditional'
/** What sits at the bottom of a conversation: the quick-reply box, a bar of
 *  reply/forward/delete buttons, or nothing. */
export type ConversationFooter = 'reply' | 'actions' | 'none'
/** Whom a reply goes to when the user picked neither Reply nor Reply all: the
 *  quick-reply box and the reply shortcut. */
export type DefaultReply = 'reply' | 'all'
/** The thread actions that can be pinned to the conversation toolbar's left
 *  pill, in the order Settings lists the unpinned ones. */
export const CONVERSATION_TOOLBAR_ACTIONS = [
  'archive',
  'spam',
  'delete',
  'unread',
  'tasks',
  'star',
  'print',
  'saveEml',
  'openInNewWindow',
  'mute',
] as const
export type ConversationToolbarAction = (typeof CONVERSATION_TOOLBAR_ACTIONS)[number]
export const DEFAULT_CONVERSATION_TOOLBAR: ConversationToolbarAction[] = ['archive', 'delete', 'tasks', 'star']
/** The buttons the bar at the bottom of a conversation can have, in the order
 *  Settings lists the hidden ones: the toolbar's actions and a few more. */
export const CONVERSATION_FOOTER_ACTIONS = [
  'reply',
  'replyAll',
  'forward',
  'archive',
  'delete',
  'move',
  'unread',
  'star',
  'tags',
  'tasks',
  'spam',
  'print',
  'saveEml',
  'openInNewWindow',
  'mute',
] as const satisfies readonly (ConversationToolbarAction | 'reply' | 'replyAll' | 'forward' | 'move' | 'tags')[]
export type ConversationFooterAction = (typeof CONVERSATION_FOOTER_ACTIONS)[number]
export const DEFAULT_CONVERSATION_FOOTER_ACTIONS: ConversationFooterAction[] = [
  'reply',
  'replyAll',
  'forward',
  'delete',
]
export type KanbanBoardColumn = {
  accountId: string
  folderId: string
  /** A saved search: the column lists only this folder's matches for it. */
  query?: string
}
export type KanbanBoard = {
  id: string
  name: string
  columns: KanbanBoardColumn[]
  /** Custom rail/header image, e.g. "/media/avatars/kb-…/<uuid>.png". Unset = Columns3 tile. */
  avatarUrl?: string
  /** Background behind the board's columns. Unset = plain theme surface. */
  wallpaper?: ChatWallpaper | null
  /** Show the board's unread count on its rail tile. Unset = off. */
  showUnreadBadge?: boolean
}

/** Proxy transport, or 'off' for direct connections. */
export type ProxyMode = 'off' | 'http' | 'socks5'

/**
 * Proxy endpoint, shared by the app-wide setting and the per-account override.
 * An empty `username` means the proxy needs no authentication.
 */
export type ProxySettings = {
  mode: ProxyMode
  host: string
  /** 0 while the field is empty; the core treats that as "no proxy". */
  port: number
  username: string
  password: string
}

export const EMPTY_PROXY: ProxySettings = {
  mode: 'off',
  host: '',
  port: 0,
  username: '',
  password: '',
}

export type Settings = {
  /**
   * Active built-in or custom theme id while not following the system. The
   * theme's appearance controls light/dark mode.
   */
  themeId: string
  /** Whether the theme switches between `lightThemeId` and `darkThemeId` with the OS appearance. */
  themeFollowSystem: boolean
  /** Theme painted while following the system and the OS is light. */
  lightThemeId: string
  /** Theme painted while following the system and the OS is dark. */
  darkThemeId: string
  /** User-created themes (see lib/themes.ts). */
  customThemes: CustomTheme[]
  /** Interface font: '' for Inter, a lib/fonts option id, or a typed family name. */
  fontFamily: string
  /** Font for message bodies; '' follows the interface font. */
  messageFontFamily: string
  /** App-wide text size, in percent of the default (see lib/fonts). */
  fontScale: number
  /** Message body text size, in percent, applied on top of `fontScale`. */
  messageFontScale: number
  showRealAvatars: boolean
  /** Whether thread list rows show the sender avatar; off gives denser rows. */
  showThreadAvatars: boolean
  /** Whether thread list rows give the preview its own line under the subject
   *  (sender, subject, preview), instead of running it after the subject. */
  threadPreviewLine: boolean
  /** Whether a message that brings its own light design is drawn inverted under
   *  a dark theme, instead of as a light card (see `darkensCanvas`). */
  darkMessageBodies: boolean
  /** Whether a bubble shrinks a table too wide for it to fit, instead of scrolling it. */
  autoFitMessages: boolean
  /** Whether to overlay an inbox unread-count badge on side navigation account avatars. */
  showUnreadAccountBadge: boolean
  sendShortcut: SendShortcut
  /** Chat bubbles or the traditional stacked reading view (desktop only). */
  conversationLayout: ConversationLayout
  /** One of MARK_AS_READ_CHOICES. */
  markAsReadAfter: number
  conversationFooter: ConversationFooter
  /** The buttons at the bottom of a conversation, in their order, where
   *  `conversationFooter` puts buttons there. */
  conversationFooterActions: ConversationFooterAction[]
  defaultReply: DefaultReply
  /** The actions pinned to the conversation toolbar, in order; the rest stay
   *  in its ⋯ menu (desktop only). */
  conversationToolbar: ConversationToolbarAction[]
  /** Whether chat bubbles grow to fit long bodies instead of scrolling inside a
   *  capped box, so only the conversation scrolls (desktop only). */
  chatFullMessages: boolean
  /** Whether a long body in a chat bubble scrolls inside a capped box instead
   *  of folding to its first lines. Ignored with `chatFullMessages`. */
  chatScrollLongMessages: boolean
  /** Whether native spell checking is requested in composer prose fields. */
  spellCheck: boolean
  /** Whether replies carry the message they answer, quoted under the reply text. */
  quoteReplies: boolean
  /** The format new messages, replies and forwards start in. */
  composeFormat: ComposeFormat
  /** Recipient autocomplete offers only contacts saved in an address book. */
  suggestContactsFrom: SuggestContactsFrom
  /** End-to-end encryption: encrypt by default when every recipient has a key
   * (accounts with encryption on). The user can still turn it off per message. */
  encryptWhenPossible: boolean
  /**
   * App-wide signature HTML, inserted into new messages and replies. Accounts
   * follow this unless they carry their own override (see Account.signature).
   * Empty means "no signature".
   */
  signature: string
  /**
   * Sender addresses (bare, lowercased) whose remote content always loads,
   * whatever an account's own "load remote images" toggle says.
   */
  remoteImageSenders: string[]
  /** Ordered user-created kanban boards. */
  kanbanBoards: KanbanBoard[]
  /** Ordered user-created views, each merging chosen folders into one list. */
  customViews: CustomView[]
  threadListWidth: number
  kanbanPaneWidth: number
  /** Pixel width used by every expanded kanban column. */
  kanbanColumnWidth: number
  /**
   * Whether the board keeps its horizontal scroll position while a card or
   * column is being dragged, instead of auto-scrolling toward the pointer.
   */
  kanbanLockScroll: boolean
  /**
   * Whether a conversation can open in a tab of its own (a notification, a
   * Ctrl-click, a double click that keeps it). Off, each shows in Current, so
   * one conversation is open at a time.
   */
  conversationTabs: boolean
  /** kanbanColumnKey -> whether the column is collapsed to a vertical bar. */
  kanbanMinimizedColumns: Record<string, boolean>
  /** Account ids hidden from the desktop side navigation. */
  hiddenSideNavAccounts: string[]
  /** Mail and chat account ids in the desktop side navigation's order, once
   *  arranged there with a chat account among them: see `states/rail`. */
  sideNavAccountOrder: string[]
  /** Whether the synthetic unified inbox appears in the desktop side navigation. */
  showUnifiedInboxInSideNav: boolean
  showAllChatsInSideNav: boolean
  /** Whether the full calendar has an item in the desktop side navigation. */
  showCalendarInSideNav: boolean
  /**
   * Whether the optional Tasks surface is available. Off by default: an upgrade
   * shouldn't grow a rail entry nobody asked for. The tasks themselves live in
   * the core's own tables, not here — this is only whether the app shows them.
   */
  tasksEnabled: boolean
  /** Whether the optional calendar is available, like [tasksEnabled]. */
  calendarEnabled: boolean
  /** Label weeks with their ISO week numbers in the calendar. */
  calendarWeekNumbers: boolean
  /** Default alert for timed events, minutes before start or NO_ALERT. Read by the core. */
  reminderLeadMinutes: number
  /** Default alert for all-day events, days before at 09:00 or NO_ALERT. Read by the core. */
  reminderAllDayDays: number
  /** The calendar new events start in: a synced calendar's id, 'local' for
   * this device, or empty for the one the last event went in. */
  defaultCalendar: string
  /** The synced calendar accepted invitations are filed in; empty for this
   * device. Read by the core, which falls back to this device when the
   * calendar is gone or read-only. */
  inviteCalendar: string
  /** Whether this device's own calendar is used. Off keeps its events, unseen
   * and without alerts, while a synced calendar can take new ones. Read by
   * the core; see [localCalendarOn] in states/calendar.ts. */
  localCalendarEnabled: boolean
  /** Whether every invitation that arrives goes in the calendar right away,
   * unanswered, on this device. Off by default. Read by the core. */
  autoAddInvites: boolean
  /**
   * Whether the window's close button hides Meron to the tray instead of
   * quitting (Linux and Windows; macOS keeps its own close/quit split).
   */
  closeToTray: boolean
  /** Whether the Windows taskbar icon shows an unread count overlay badge. */
  showTaskbarUnreadBadge: boolean
  /** Whether the core finds one-time codes in verification mail and offers
   * them for copying, in the message and its notification. Off by default:
   * the code then shows in notification text. Read by the core. */
  detectOneTimeCodes: boolean
  /** Daily ranges ("HH:MM" local times; one may run past midnight), each
   * switched on or off on its own, during which new mail raises no OS
   * notification. This device only; read by the core, which marks each
   * `mail.newMessages` event that arrives inside an enabled range as quiet. */
  quietHours: QuietRange[]
  monochromeTrayIcon: boolean
  /** Whether the app icon is drawn in `appIconColour` instead of as shipped
   * (see lib/appIconStyle.ts). */
  appIconCustom: boolean
  /** "#rrggbb"; kept while the shipped icon is in use. */
  appIconColour: string
  /** Whether to poll for new releases in the background (see states/update.ts). */
  autoUpdateCheck: boolean
  /** Version whose update banner the user dismissed, so it doesn't nag. */
  dismissedUpdateVersion: string | null
  language: SupportedI18nLanguage | null
  /** The clock times are written on, 12 or 24 hours. */
  timeFormat: TimeFormat
  dateFormat: DateFormat
  firstDayOfWeek: FirstDayOfWeek
  /** Rebound keyboard shortcuts, keyed by shortcut id (see lib/shortcuts.ts). */
  shortcutOverrides: ShortcutOverrides
  /**
   * App-wide proxy for mail sockets, feed fetches and OAuth calls. Accounts
   * follow this unless they carry their own override (see AccountProxyCard).
   */
  proxy: ProxySettings
  /** Last chosen mail translation target BCP-47 tag (empty = derive from app locale). */
  translationTarget: string
  /** Preferred meronpan backend id (empty = auto-pick first available). */
  translationBackend: string
  /** Backend ids for which the user accepted the one-time external-send notice. */
  translationOptedInBackends: string[]
}

export const KANBAN_COLUMN_DEFAULT_WIDTH = 360
export const KANBAN_COLUMN_MIN_WIDTH = 240
export const KANBAN_COLUMN_MAX_WIDTH = 700

// The field <-> DB row mapping. Add a field here and it persists automatically;
// nothing else needs to change.
const DB_KEY = {
  themeId: 'theme_id',
  themeFollowSystem: 'theme_follow_system',
  lightThemeId: 'light_theme_id',
  darkThemeId: 'dark_theme_id',
  customThemes: 'custom_themes',
  fontFamily: 'font_family',
  messageFontFamily: 'message_font_family',
  fontScale: 'font_scale',
  messageFontScale: 'message_font_scale',
  showRealAvatars: 'show_real_avatars',
  showThreadAvatars: 'show_thread_avatars',
  threadPreviewLine: 'thread_preview_line',
  darkMessageBodies: 'dark_message_bodies',
  autoFitMessages: 'auto_fit_messages',
  showUnreadAccountBadge: 'show_unread_account_badge',
  sendShortcut: 'send_shortcut',
  conversationLayout: 'conversation_layout',
  markAsReadAfter: 'mark_as_read_after',
  conversationFooter: 'conversation_footer',
  conversationFooterActions: 'conversation_footer_actions',
  defaultReply: 'default_reply',
  conversationToolbar: 'conversation_toolbar',
  chatFullMessages: 'chat_full_messages',
  chatScrollLongMessages: 'chat_scroll_long_messages',
  spellCheck: 'spell_check',
  quoteReplies: 'quote_replies',
  composeFormat: 'compose_format',
  suggestContactsFrom: 'suggest_contacts_from',
  encryptWhenPossible: 'encrypt_when_possible',
  signature: 'signature',
  remoteImageSenders: 'remote_image_senders',
  kanbanBoards: 'kanban_boards',
  customViews: 'custom_views',
  threadListWidth: 'thread_list_width',
  kanbanPaneWidth: 'kanban_pane_width',
  kanbanColumnWidth: 'kanban_column_width',
  kanbanLockScroll: 'kanban_lock_scroll',
  conversationTabs: 'conversation_tabs',
  kanbanMinimizedColumns: 'kanban_minimized_columns',
  hiddenSideNavAccounts: 'hidden_sidenav_accounts',
  sideNavAccountOrder: 'sidenav_account_order',
  showUnifiedInboxInSideNav: 'show_unified_inbox_in_sidenav',
  showAllChatsInSideNav: 'show_all_chats_in_sidenav',
  showCalendarInSideNav: 'show_calendar_in_sidenav',
  tasksEnabled: 'tasks_enabled',
  calendarEnabled: 'calendar_enabled',
  calendarWeekNumbers: 'calendar_week_numbers',
  reminderLeadMinutes: 'reminder_lead_minutes',
  reminderAllDayDays: 'reminder_all_day_days',
  defaultCalendar: 'default_calendar',
  inviteCalendar: 'invite_calendar',
  localCalendarEnabled: 'local_calendar_enabled',
  autoAddInvites: 'auto_add_invites',
  closeToTray: 'close_to_tray',
  showTaskbarUnreadBadge: 'show_taskbar_unread_badge',
  detectOneTimeCodes: 'detect_one_time_codes',
  quietHours: 'quiet_hours',
  autoUpdateCheck: 'auto_update_check',
  dismissedUpdateVersion: 'dismissed_update_version',
  language: 'language',
  timeFormat: 'time_format',
  dateFormat: 'date_format',
  firstDayOfWeek: 'first_day_of_week',
  shortcutOverrides: 'shortcut_overrides',
  proxy: 'proxy',
  translationTarget: 'translation_target',
  translationBackend: 'translation_backend',
  translationOptedInBackends: 'translation_opted_in_backends',
} satisfies Record<Exclude<keyof Settings, 'monochromeTrayIcon' | 'appIconCustom' | 'appIconColour'>, string>

/** Keys to request from `app.prefsGet` on boot. */
export const SETTINGS_DB_KEYS = Object.values(DB_KEY)

const isMac = /mac|iphone|ipad|ipod/i.test(navigator.userAgent + ' ' + (navigator.platform ?? ''))

/** Human-readable key combo for a send shortcut, e.g. "Enter" or "⌘+Enter". */
/** The format the full editor starts in: `auto` follows the account for a new
 * message and the original for a reply or forward. */
export type ComposeFormat = 'auto' | 'rich' | 'plain'

/** Which addresses from mail recipient autocomplete offers, besides the
 * address books: every one, those mail was sent to, or none. */
export type SuggestContactsFrom = 'everyone' | 'written' | 'none'

export function sendShortcutLabel(shortcut: SendShortcut): string {
  if (shortcut === 'mod_enter') return isMac ? '⌘+Enter' : 'Ctrl+Enter'
  return 'Enter'
}

/**
 * Whether a keydown in the composer should send, given the active shortcut.
 * Enter mode: bare Enter (Shift+Enter inserts a newline).
 * Cmd/Ctrl+Enter mode: Enter inserts a newline, the modifier combo sends.
 */
export function isSendKey(
  e: {
    key: string
    shiftKey: boolean
    ctrlKey: boolean
    metaKey: boolean
    keyCode?: number
    nativeEvent?: { isComposing?: boolean }
  },
  shortcut: SendShortcut,
): boolean {
  if (e.key !== 'Enter') return false
  // An input method still composing keeps its keys (Enter picks a candidate);
  // WebKit reports that as keyCode 229.
  if (e.nativeEvent?.isComposing || e.keyCode === 229) return false
  if (shortcut === 'mod_enter') return (e.metaKey || e.ctrlKey) && !e.shiftKey
  return !e.shiftKey && !e.metaKey && !e.ctrlKey
}

// Theme is the only setting read before boot finishes (the sidecar load is
// async), so it keeps a synchronous localStorage bootstrap to avoid a
// light-on-dark first-paint flash. The DB rows stay authoritative.
const THEME_CACHE_KEY = 'meron-theme-cache'

type ThemeSelection = Pick<Settings, 'themeId' | 'themeFollowSystem' | 'lightThemeId' | 'darkThemeId' | 'customThemes'>

const DARK_SCHEME_QUERY = '(prefers-color-scheme: dark)'

function mediaAppearance(): Appearance {
  try {
    return window.matchMedia(DARK_SCHEME_QUERY).matches ? 'dark' : 'light'
  } catch {
    return 'light'
  }
}

function bootstrapThemeSelection(): ThemeSelection & { systemAppearance: Appearance } {
  const nonEmpty = (value: unknown, fallback: string) => (typeof value === 'string' && value ? value : fallback)
  try {
    const raw = localStorage.getItem(THEME_CACHE_KEY)
    if (raw) {
      const parsed = JSON.parse(raw) as Record<string, unknown>
      return {
        themeId: nonEmpty(parsed.themeId, DEFAULT_LIGHT_ID),
        themeFollowSystem: parsed.themeFollowSystem === true,
        lightThemeId: nonEmpty(parsed.lightThemeId, DEFAULT_LIGHT_ID),
        darkThemeId: nonEmpty(parsed.darkThemeId, DEFAULT_DARK_ID),
        customThemes: sanitizeCustomThemes(parsed.customThemes) ?? [],
        // The last appearance the backend reported: the webview's own media
        // query reflects the app's pinned appearance, not the system's.
        systemAppearance:
          parsed.systemAppearance === 'dark' || parsed.systemAppearance === 'light'
            ? parsed.systemAppearance
            : mediaAppearance(),
      }
    }
  } catch {
    // Corrupt cache: fall through to defaults; the DB hydrate will repair it.
  }
  return {
    themeId: DEFAULT_LIGHT_ID,
    themeFollowSystem: false,
    lightThemeId: DEFAULT_LIGHT_ID,
    darkThemeId: DEFAULT_DARK_ID,
    customThemes: [],
    systemAppearance: mediaAppearance(),
  }
}

const themeBootstrap = bootstrapThemeSelection()

/**
 * The OS light/dark preference, which a theme following the system resolves
 * against. Fed by the backend (see watchSystemAppearance); not a setting.
 */
export const systemAppearance$ = observable<Appearance>(themeBootstrap.systemAppearance)

// Typography, like the theme, is painted before the DB rows arrive, so it keeps
// its own localStorage mirror to avoid a reflow from the default font/size to
// the chosen one. The DB rows stay authoritative.
const FONT_CACHE_KEY = 'meron-font-cache'

type FontSelection = Pick<Settings, 'fontFamily' | 'messageFontFamily' | 'fontScale' | 'messageFontScale'>

const DEFAULT_FONTS: FontSelection = {
  fontFamily: '',
  messageFontFamily: '',
  fontScale: DEFAULT_FONT_SCALE,
  messageFontScale: DEFAULT_FONT_SCALE,
}

// The chosen families feed the --font-sans / --font-message chains in index.css
// (which append the locale's CJK stack and the generic fallbacks), and the text
// size scales the root font size the rem-based text utilities are sized against.
function applyFontSelection(fonts: FontSelection) {
  const root = document.documentElement
  const ui = fontStack(fonts.fontFamily)
  const message = fontStack(fonts.messageFontFamily)
  // Clearing the var (rather than writing the default) lets the index.css
  // fallback paint, so devtools shows one source for the default typography.
  if (ui) root.style.setProperty('--me-font-ui', ui)
  else root.style.removeProperty('--me-font-ui')
  if (message) root.style.setProperty('--me-font-message', message)
  else root.style.removeProperty('--me-font-message')

  const scale = clampFontScale(fonts.fontScale)
  if (scale === DEFAULT_FONT_SCALE) root.style.removeProperty('font-size')
  else root.style.fontSize = `${(BASE_ROOT_FONT_SIZE * scale) / 100}px`

  // Message bodies multiply their own size on top (the app-wide size already
  // reaches them through the root font size). The frames can't see this var —
  // they get a pixel size baked into their stylesheet instead.
  const messageScale = clampMessageFontScale(fonts.messageFontScale)
  if (messageScale === DEFAULT_FONT_SCALE) root.style.removeProperty('--me-message-scale')
  else root.style.setProperty('--me-message-scale', String(messageScale / 100))
}

function bootstrapFontSelection(): FontSelection {
  try {
    const raw = localStorage.getItem(FONT_CACHE_KEY)
    if (raw) {
      const parsed = JSON.parse(raw) as Record<string, unknown>
      return {
        fontFamily: sanitizeFontChoice(parsed.fontFamily) ?? '',
        messageFontFamily: sanitizeFontChoice(parsed.messageFontFamily) ?? '',
        fontScale: sanitizeFontScale(parsed.fontScale) ?? DEFAULT_FONT_SCALE,
        messageFontScale: sanitizeFontScale(parsed.messageFontScale, MAX_MESSAGE_FONT_SCALE) ?? DEFAULT_FONT_SCALE,
      }
    }
  } catch {
    // Corrupt cache: fall through to defaults; the DB hydrate will repair it.
  }
  return DEFAULT_FONTS
}

const fontBootstrap = bootstrapFontSelection()
applyFontSelection(fontBootstrap)

// Like the theme, the active locale is reflected to <html lang>/dir so CJK glyph
// selection (:lang() in index.css) and RTL paint correctly. The DB row loads
// async, so a localStorage mirror lets us set it synchronously at first paint;
// it falls back to the OS locale until the DB hydrates. DB rows stay
// authoritative — this cache is only a paint-time hint.
const LANG_CACHE_KEY = 'meron-language-cache'

/** Reflect a locale to the document and refresh the paint-time cache. */
export function applyDocumentLanguage(lang: SupportedI18nLanguage) {
  const root = document.documentElement
  // Our codes use "_" (zh_Hant, pt_BR); the lang attribute wants BCP-47 "-".
  root.lang = lang.replace('_', '-')
  root.dir = lang === 'ar' ? 'rtl' : 'ltr'
  try {
    localStorage.setItem(LANG_CACHE_KEY, lang)
  } catch {
    // Storage unavailable: the attribute is still set, only the cache is skipped.
  }
}

const systemLanguage = () => resolveI18nLanguageFromWebLocale(navigator.language) ?? 'en'

/** The language shown until the DB row arrives: the last one, or the system's. */
export const startupLanguage: SupportedI18nLanguage = (() => {
  let cached: SupportedI18nLanguage | null = null
  try {
    cached = normalizeI18nLanguage(localStorage.getItem(LANG_CACHE_KEY))
  } catch {
    // Storage unavailable: the system's language it is.
  }
  const language = cached ?? systemLanguage()
  applyDocumentLanguage(language)
  return language
})()

const settingsRead$ = observable(false)

/** The language to show: the one chosen, or the system's. */
export const appLanguage = (): SupportedI18nLanguage =>
  settings$.language.get() ?? (settingsRead$.get() ? systemLanguage() : startupLanguage)

export const settings$ = observable<Settings>({
  themeId: themeBootstrap.themeId,
  themeFollowSystem: themeBootstrap.themeFollowSystem,
  lightThemeId: themeBootstrap.lightThemeId,
  darkThemeId: themeBootstrap.darkThemeId,
  customThemes: themeBootstrap.customThemes,
  fontFamily: fontBootstrap.fontFamily,
  messageFontFamily: fontBootstrap.messageFontFamily,
  fontScale: fontBootstrap.fontScale,
  messageFontScale: fontBootstrap.messageFontScale,
  showRealAvatars: false,
  showThreadAvatars: true,
  threadPreviewLine: false,
  darkMessageBodies: false,
  autoFitMessages: false,
  showUnreadAccountBadge: false,
  sendShortcut: 'mod_enter',
  conversationLayout: 'chat',
  markAsReadAfter: 0,
  conversationFooter: 'reply',
  conversationFooterActions: DEFAULT_CONVERSATION_FOOTER_ACTIONS,
  defaultReply: 'reply',
  conversationToolbar: DEFAULT_CONVERSATION_TOOLBAR,
  chatFullMessages: false,
  chatScrollLongMessages: false,
  spellCheck: true,
  quoteReplies: false,
  composeFormat: 'auto',
  suggestContactsFrom: 'everyone',
  encryptWhenPossible: true,
  signature: '',
  remoteImageSenders: [],
  kanbanBoards: [],
  customViews: [],
  threadListWidth: 350,
  kanbanPaneWidth: 33,
  kanbanColumnWidth: KANBAN_COLUMN_DEFAULT_WIDTH,
  kanbanLockScroll: false,
  conversationTabs: true,
  kanbanMinimizedColumns: {},
  hiddenSideNavAccounts: [],
  sideNavAccountOrder: [],
  showUnifiedInboxInSideNav: true,
  showAllChatsInSideNav: true,
  showCalendarInSideNav: true,
  tasksEnabled: true,
  calendarEnabled: true,
  calendarWeekNumbers: false,
  reminderLeadMinutes: DEFAULT_ALERT_MINUTES,
  reminderAllDayDays: DEFAULT_ALL_DAY_ALERT_DAYS,
  defaultCalendar: '',
  inviteCalendar: '',
  localCalendarEnabled: true,
  autoAddInvites: false,
  closeToTray: true,
  showTaskbarUnreadBadge: true,
  detectOneTimeCodes: false,
  quietHours: [],
  // Boot gets the native saved choice/default before hydrating settings.
  monochromeTrayIcon: false,
  appIconCustom: false,
  appIconColour: DEFAULT_APP_ICON_COLOUR,
  autoUpdateCheck: true,
  dismissedUpdateVersion: null,
  language: null,
  timeFormat: 'system',
  dateFormat: 'system',
  firstDayOfWeek: 'system',
  shortcutOverrides: {},
  proxy: EMPTY_PROXY,
  translationTarget: '',
  translationBackend: '',
  translationOptedInBackends: [],
})

// The backend decides what the close button does, so hand it the setting. Its
// default matches ours, so only a change (hydration included) needs sending.
settings$.closeToTray.onChange(({ value }) => {
  if (new URLSearchParams(window.location.search).has('eml')) return
  void invoke('window.setCloseToTray', { enabled: value }).catch(() => {})
})

// Native hydration only updates the UI; user changes persist through the
// ordered native style updater rather than the core settings table.
settings$.monochromeTrayIcon.onChange(({ value }) => {
  if (!hydrating) setTrayStyle(value)
})

// Native storage owns the app icon too. Either field changing sends both.
const sendAppIcon = () => {
  if (!hydrating) setAppIcon({ custom: settings$.appIconCustom.peek(), colour: settings$.appIconColour.peek() })
}
settings$.appIconCustom.onChange(sendAppIcon)
settings$.appIconColour.onChange(sendAppIcon)

/** Whether this platform lets the app replace its icon; set at boot. */
export const appIconSupported$ = observable(false)

/** The backend's platform ("darwin", "linux", "windows"), for the setting's hint. */
export const appIconPlatform$ = observable('')

// lib/shortcuts resolves chords from a local mirror, so keep it in step with the
// persisted overrides (hydration included — onChange fires for those too).
settings$.shortcutOverrides.onChange(({ value }) => setShortcutOverrides(value))

// lib/dateLocale writes dates and times, from a mirror like the shortcuts'.
settings$.timeFormat.onChange(({ value }) => setTimeFormat(value))
settings$.dateFormat.onChange(({ value }) => setDateFormat(value))
settings$.firstDayOfWeek.onChange(({ value }) => setFirstDay(value))

/** Repaint typography and refresh its paint-time cache. */
function syncFonts() {
  const fonts: FontSelection = {
    fontFamily: settings$.fontFamily.peek(),
    messageFontFamily: settings$.messageFontFamily.peek(),
    fontScale: settings$.fontScale.peek(),
    messageFontScale: settings$.messageFontScale.peek(),
  }
  applyFontSelection(fonts)
  try {
    localStorage.setItem(FONT_CACHE_KEY, JSON.stringify(fonts))
  } catch {
    // Storage unavailable: only the next first-paint hint is lost.
  }
}
settings$.fontFamily.onChange(syncFonts)
settings$.messageFontFamily.onChange(syncFonts)
settings$.fontScale.onChange(syncFonts)
settings$.messageFontScale.onChange(syncFonts)

// Suppress persistence while applying values loaded from the DB, so hydration
// doesn't immediately echo them back.
let hydrating = false

// The sequence stamp of the last write sent for each DB key. The sidecar runs
// each request on its own task, so two writes to one row can land out of order —
// a whole-value row (the remote-content allowlist, the board list) would then
// resurrect the value the user just replaced. Stamping instead of queueing keeps
// every write on the wire immediately, so nothing is left pending behind a slow
// call: the sidecar applies the newest stamp and drops the straggler.
const writeSeq = new Map<string, number>()

// These counters restart at 1 whenever this module is re-evaluated — a WebView
// reload, which the sidecar outlives — so each session labels its writes, and
// boot hands this label to the sidecar with its prefs read (`app.prefsGet`) to
// take over write ordering from the session before it. Without that, a reloaded
// window's edits would be dropped as stragglers, or a request left over from
// before the reload could overwrite them.
export const WRITE_SESSION = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`

const lastWrite = new Map<string, Promise<unknown>>()

/** How many writes of a setting this page has sent: a read started before
 *  the count moved may hold a value older than the one now shown. */
export function settingWrites(key: string): number {
  return writeSeq.get(key) ?? 0
}

/** Settles once this page's writes of the settings sent so far have, failed
 *  or not: a read sent after them sees them. */
export async function settingWritesLanded(keys: string[]): Promise<void> {
  await Promise.all(keys.map((key) => lastWrite.get(key)?.catch(() => {})))
}

/** Settles with the newest write of a setting: for callers whose next request
 *  has the core read that setting. Rejects when the write failed. */
export async function settingSaved(field: keyof typeof DB_KEY): Promise<void> {
  await lastWrite.get(DB_KEY[field])
}

function persistSetting(key: string, value: unknown) {
  if (threadWindowSession) {
    void invoke('threadWindow.setSetting', { key, value }).catch(console.error)
    return
  }
  const seq = (writeSeq.get(key) ?? 0) + 1
  writeSeq.set(key, seq)
  const write = invoke('app.prefsSet', { key, value, seq, session: WRITE_SESSION, notify_windows: true })
  lastWrite.set(key, write)
  void write.catch(() => {})
}

// Apply through hydration to validate/normalise the incoming value, then write
// once under the main window's session, even when its local value was unchanged.
export function applyThreadWindowSetting(key: string, value: unknown) {
  const entry = Object.entries(DB_KEY).find(([, dbKey]) => dbKey === key)
  if (!entry || threadWindowSession) return
  hydrateSettings({ [key]: value })
  persistSetting(key, settings$[entry[0] as keyof typeof DB_KEY].peek())
}

// The single persistence path: when a field changes, write just that field to
// its row. Replaces the old per-field onChange handlers scattered across states.
settings$.onChange(({ changes }) => {
  if (hydrating) return
  const seen = new Set<string>()
  for (const change of changes) {
    const field = change.path[0] as keyof typeof DB_KEY | undefined
    if (!field || seen.has(field) || !(field in DB_KEY)) continue
    seen.add(field)
    persistSetting(DB_KEY[field], settings$[field].get())
  }
})

function findTheme(id: string): ThemeDef | undefined {
  return settings$.customThemes.peek().find((theme) => theme.id === id) ?? builtinTheme(id)
}

/**
 * The theme chosen for one appearance while following the system. A stale id
 * (deleted custom theme, renamed builtin), or a custom theme since edited to the
 * other appearance, falls back to that appearance's default.
 */
export function followedThemeDef(appearance: Appearance): ThemeDef {
  const id = appearance === 'dark' ? settings$.darkThemeId.peek() : settings$.lightThemeId.peek()
  const theme = findTheme(id)
  return theme?.appearance === appearance ? theme : builtinTheme(defaultThemeId(appearance))!
}

/** The theme that should currently be painted, after fallbacks. */
export function resolveThemeDef(): ThemeDef {
  if (settings$.themeFollowSystem.peek()) return followedThemeDef(systemAppearance$.peek())
  // A stale id (deleted custom theme, renamed builtin) falls back to Meron Light.
  return findTheme(settings$.themeId.peek()) ?? builtinTheme(DEFAULT_LIGHT_ID)!
}

/**
 * Ids of the themes the picker marks as chosen: the fixed theme, or the light
 * and dark pair while following the system. Resolved like the paint is, so a
 * stale id highlights the default that actually shows.
 */
export function chosenThemeIds(): string[] {
  if (settings$.themeFollowSystem.peek()) return [followedThemeDef('light').id, followedThemeDef('dark').id]
  return [resolveThemeDef().id]
}

// The active theme is reflected to the DOM (the `.dark` class drives Tailwind
// `dark:` variants; inline vars on <html> override the :root/.dark defaults
// from index.css) and to the localStorage bootstrap cache.
function applyActiveTheme() {
  const def = resolveThemeDef()
  const root = document.documentElement
  root.classList.toggle('dark', def.appearance === 'dark')
  // The two index.css defaults paint via the cascade; clearing the inline vars
  // (instead of re-setting them) keeps devtools and :root overrides sane.
  const isDefault = def.id === defaultThemeId(def.appearance)
  for (const key of THEME_TOKEN_KEYS) {
    if (isDefault) root.style.removeProperty(TOKEN_CSS_VAR[key])
    else root.style.setProperty(TOKEN_CSS_VAR[key], def.tokens[key])
  }
  for (const [key, value] of Object.entries(accentLabelVars(def.tokens))) {
    root.style.setProperty(key, value)
  }

  localStorage.setItem(
    THEME_CACHE_KEY,
    JSON.stringify({
      themeId: settings$.themeId.peek(),
      themeFollowSystem: settings$.themeFollowSystem.peek(),
      lightThemeId: settings$.lightThemeId.peek(),
      darkThemeId: settings$.darkThemeId.peek(),
      customThemes: settings$.customThemes.peek(),
      systemAppearance: systemAppearance$.peek(),
    }),
  )

  // The webview doesn't paint the native title bar, so hand the appearance to
  // the backend as well and let it tint the window chrome to match. Where the
  // title bar takes arbitrary colors (GTK client-side decorations) it wears
  // the side nav's, reading as one piece with the rail below it. The popups
  // WebKitGTK draws natively (<select> lists) wear the in-app menus' colors.
  if (new URLSearchParams(window.location.search).has('eml')) return
  void invoke('window.setAppearance', {
    dark: def.appearance === 'dark',
    titlebar: toHex(def.tokens.bgSideNav),
    titlebarText: toHex(sideNavInkColor(def.tokens)),
    popup: toHex(def.tokens.bgChats),
    popupText: toHex(def.tokens.textPrimary),
  }).catch(() => {})
}
applyActiveTheme()
settings$.themeId.onChange(applyActiveTheme)
settings$.themeFollowSystem.onChange(applyActiveTheme)
settings$.lightThemeId.onChange(applyActiveTheme)
settings$.darkThemeId.onChange(applyActiveTheme)
systemAppearance$.onChange(applyActiveTheme)
// Editing the active custom theme must repaint live.
settings$.customThemes.onChange(applyActiveTheme)

/**
 * Keep `systemAppearance$` on the OS preference: the backend reports it once
 * asked and again on every change. Where it has no source (a platform without
 * one, a desktop without the settings portal, a plain browser), the webview's
 * media query stands in. Returns the unsubscribe.
 */
function watchSystemAppearance(): () => void {
  let fromBackend = false
  const report = (detail: unknown) => {
    const dark = (detail as { dark?: unknown } | null)?.dark
    if (typeof dark !== 'boolean') return
    fromBackend = true
    systemAppearance$.set(dark ? 'dark' : 'light')
  }

  let media: MediaQueryList | null = null
  const onMedia = () => {
    if (!fromBackend && media) systemAppearance$.set(media.matches ? 'dark' : 'light')
  }
  try {
    media = window.matchMedia(DARK_SCHEME_QUERY)
    media.addEventListener('change', onMedia)
  } catch {
    media = null
  }

  const eventsOn = (window as any).runtime?.EventsOn
  const unsubscribe = typeof eventsOn === 'function' ? eventsOn('system.appearance', report) : null
  void invoke<{ dark: boolean | null }>('system.appearance')
    .then((result) => {
      report(result)
      onMedia()
    })
    .catch(onMedia)

  return () => {
    media?.removeEventListener('change', onMedia)
    if (typeof unsubscribe === 'function') unsubscribe()
  }
}

/** Keep the "System" time format on the desktop's clock, where the backend can
 * read it. Returns the unsubscribe. */
function watchSystemClock(): () => void {
  const report = (detail: unknown) => {
    const hour24 = (detail as { hour24?: unknown } | null)?.hour24
    if (typeof hour24 === 'boolean') setSystemHour24(hour24)
  }
  const eventsOn = (window as any).runtime?.EventsOn
  const unsubscribe = typeof eventsOn === 'function' ? eventsOn('system.clock', report) : null
  void invoke('system.clock')
    .then(report)
    .catch(() => {})
  return () => {
    if (typeof unsubscribe === 'function') unsubscribe()
  }
}

/** The same for its region and first day of the week. */
function watchSystemDates(): () => void {
  const report = (detail: unknown) => {
    const { locale, first_day: day } = (detail ?? {}) as { locale?: unknown; first_day?: unknown }
    setSystemDates(typeof locale === 'string' ? locale : null, typeof day === 'number' ? day : null)
  }
  const eventsOn = (window as any).runtime?.EventsOn
  const unsubscribe = typeof eventsOn === 'function' ? eventsOn('system.dates', report) : null
  void invoke('system.dates')
    .then(report)
    .catch(() => {})
  return () => {
    if (typeof unsubscribe === 'function') unsubscribe()
  }
}

/** Follow what Meron takes from the desktop: light or dark, the clock, and how
 * dates and weeks are shown. */
export function watchSystemPreferences(): () => void {
  const stops = [watchSystemAppearance(), watchSystemClock(), watchSystemDates()]
  return () => stops.forEach((stop) => stop())
}

/**
 * Pick a theme. While following the system it becomes the choice for its own
 * appearance; otherwise it is the active theme, and its appearance controls
 * light/dark mode.
 */
export function selectTheme(def: ThemeDef) {
  if (!settings$.themeFollowSystem.peek()) settings$.themeId.set(def.id)
  else if (def.appearance === 'dark') settings$.darkThemeId.set(def.id)
  else settings$.lightThemeId.set(def.id)
}

/**
 * Turn following the system on or off without changing what is on screen when
 * the system already matches: the painted theme becomes the pick for its
 * appearance, or the fixed theme when turning off.
 */
export function setThemeFollowSystem(enabled: boolean) {
  if (enabled === settings$.themeFollowSystem.peek()) return
  const current = resolveThemeDef()
  if (!enabled) settings$.themeId.set(current.id)
  else if (current.appearance === 'dark') settings$.darkThemeId.set(current.id)
  else settings$.lightThemeId.set(current.id)
  settings$.themeFollowSystem.set(enabled)
}

/** Add or replace a custom theme and make it the active choice for its appearance. */
export function upsertCustomTheme(theme: CustomTheme) {
  const current = settings$.customThemes.peek()
  const exists = current.some((item) => item.id === theme.id)
  settings$.customThemes.set(
    exists ? current.map((item) => (item.id === theme.id ? theme : item)) : [...current, theme],
  )
  selectTheme(theme)
}

/** Delete a custom theme; if it was selected, its appearance falls back to the default. */
export function deleteCustomTheme(id: string) {
  const current = settings$.customThemes.peek()
  const theme = current.find((item) => item.id === id)
  if (!theme) return
  settings$.customThemes.set(current.filter((item) => item.id !== id))
  if (settings$.themeId.peek() === id) settings$.themeId.set(DEFAULT_LIGHT_ID)
  if (settings$.lightThemeId.peek() === id) settings$.lightThemeId.set(DEFAULT_LIGHT_ID)
  if (settings$.darkThemeId.peek() === id) settings$.darkThemeId.set(DEFAULT_DARK_ID)
}

// Whether hydration found a stored kanban-boards row. An empty stored list means
// the user deleted every board, which boot must not treat as a fresh profile.
let storedKanbanBoards = false

export function hasStoredKanbanBoards(): boolean {
  return storedKanbanBoards
}

/** A saved search query as a column stores it: one line, trimmed. The column key
 * joins its parts with newlines, so a query must not carry one. */
export function normalizeKanbanColumnQuery(query: string): string {
  return query.replace(/\s+/g, ' ').trim()
}

export function sanitizeKanbanBoards(raw: unknown): KanbanBoard[] | null {
  if (!Array.isArray(raw)) return null
  const out: KanbanBoard[] = []
  const seen = new Set<string>()
  for (const item of raw) {
    if (!item || typeof item !== 'object' || Array.isArray(item)) continue
    const obj = item as Record<string, unknown>
    if (typeof obj.id !== 'string' || !obj.id || seen.has(obj.id)) continue
    const name = typeof obj.name === 'string' && obj.name.trim() ? obj.name.trim() : 'Kanban board'
    const columns = Array.isArray(obj.columns)
      ? obj.columns.flatMap((column): KanbanBoardColumn[] => {
          if (!column || typeof column !== 'object' || Array.isArray(column)) return []
          const col = column as Record<string, unknown>
          if (typeof col.accountId !== 'string' || typeof col.folderId !== 'string') return []
          if (!col.accountId || !col.folderId) return []
          const query = typeof col.query === 'string' ? normalizeKanbanColumnQuery(col.query) : ''
          return [
            query
              ? { accountId: col.accountId, folderId: col.folderId, query }
              : { accountId: col.accountId, folderId: col.folderId },
          ]
        })
      : []
    seen.add(obj.id)
    const board: KanbanBoard = { id: obj.id, name, columns }
    // Board images are app-managed uploads; only paths under /media/avatars/
    // (written by account.writeAvatarFile) are accepted.
    if (typeof obj.avatarUrl === 'string' && obj.avatarUrl.startsWith('/media/avatars/')) {
      board.avatarUrl = obj.avatarUrl
    }
    const wallpaper = sanitizeChatWallpaper(obj.wallpaper)
    if (wallpaper) board.wallpaper = wallpaper
    if (obj.showUnreadBadge === true) board.showUnreadBadge = true
    out.push(board)
  }
  return out
}

export function clampKanbanColumnWidth(width: number): number {
  return Math.round(Math.min(KANBAN_COLUMN_MAX_WIDTH, Math.max(KANBAN_COLUMN_MIN_WIDTH, width)))
}

function sanitizeBooleanMap(raw: unknown): Record<string, boolean> | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null
  const out: Record<string, boolean> = {}
  for (const [key, value] of Object.entries(raw as Record<string, unknown>)) {
    if (typeof value === 'boolean') out[key] = value
  }
  return out
}

/**
 * Coerce a stored or user-entered proxy into the canonical shape. Returns null
 * for anything unrecognizable so hydration leaves the current value alone.
 */
export function sanitizeProxy(raw: unknown): ProxySettings | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null
  const v = raw as Record<string, unknown>
  const mode = v.mode
  if (mode !== 'off' && mode !== 'http' && mode !== 'socks5') return null
  const port = typeof v.port === 'number' && Number.isFinite(v.port) ? Math.trunc(v.port) : 0
  return {
    mode,
    host: typeof v.host === 'string' ? v.host.trim() : '',
    port: port > 0 && port <= 65535 ? port : 0,
    username: typeof v.username === 'string' ? v.username : '',
    password: typeof v.password === 'string' ? v.password : '',
  }
}

/** Whether a proxy is configured well enough to actually be used. */
export function isProxyUsable(proxy: ProxySettings): boolean {
  return proxy.mode !== 'off' && proxy.host.trim() !== '' && proxy.port > 0
}

/** Known actions only, each once, in the stored order. Empty is a choice: a
 *  toolbar with nothing pinned. */
export function sanitizeConversationToolbar(raw: unknown): ConversationToolbarAction[] | null {
  const known = new Set<string>(CONVERSATION_TOOLBAR_ACTIONS)
  return sanitizeStringArray(raw)?.filter((id): id is ConversationToolbarAction => known.has(id)) ?? null
}

/** The same for the buttons at the bottom of a conversation. */
export function sanitizeConversationFooterActions(raw: unknown): ConversationFooterAction[] | null {
  const known = new Set<string>(CONVERSATION_FOOTER_ACTIONS)
  return sanitizeStringArray(raw)?.filter((id): id is ConversationFooterAction => known.has(id)) ?? null
}

function sanitizeStringArray(raw: unknown): string[] | null {
  if (!Array.isArray(raw)) return null
  const out: string[] = []
  const seen = new Set<string>()
  for (const value of raw) {
    if (typeof value !== 'string' || !value || seen.has(value)) continue
    seen.add(value)
    out.push(value)
  }
  return out
}

// The form the allowlist stores and compares: bare address, lowercased. Mirrors
// `normalize_sender` in the sidecar so both ends agree on membership.
export function normalizeSenderAddr(addr: string): string {
  const trimmed = addr.trim()
  const open = trimmed.lastIndexOf('<')
  const close = trimmed.lastIndexOf('>')
  const bare = open >= 0 && close > open ? trimmed.slice(open + 1, close) : trimmed
  return bare.trim().toLowerCase()
}

// Allow (or stop allowing) remote content from one sender address. Unlike an
// account's "load remote images" toggle this is additive and app-wide: mail
// from `addr` loads its remote content in every account.
export function setRemoteImageSender(addr: string, allowed: boolean) {
  const address = normalizeSenderAddr(addr)
  if (!address) return
  const senders = settings$.remoteImageSenders.peek().filter((sender) => sender !== address)
  const next = allowed ? [...senders, address] : senders
  if (threadWindowSession) {
    // Relay an operation, not the window's possibly stale whole allowlist.
    const wasHydrating = hydrating
    hydrating = true
    try {
      settings$.remoteImageSenders.set(next)
    } finally {
      hydrating = wasHydrating
    }
    void invoke('threadWindow.setRemoteSender', { address, allowed }).catch(console.error)
  } else settings$.remoteImageSenders.set(next)
}

export function isAccountHiddenFromSideNav(accountId: string): boolean {
  return settings$.hiddenSideNavAccounts.peek().includes(accountId)
}

export function setAccountSideNavHidden(accountId: string, hidden: boolean) {
  const current = settings$.hiddenSideNavAccounts.peek()
  const has = current.includes(accountId)
  if (hidden === has) return
  settings$.hiddenSideNavAccounts.set(hidden ? [...current, accountId] : current.filter((id) => id !== accountId))
}

/** Rebind a shortcut. Binding it back to its default clears the override. */
export function setShortcutBinding(id: ShortcutId, chord: Chord) {
  const next = { ...settings$.shortcutOverrides.peek(), [id]: chord }
  settings$.shortcutOverrides.set(sanitizeShortcutOverrides(next) ?? {})
}

/** Restore one shortcut's default chord. */
export function resetShortcutBinding(id: ShortcutId) {
  const current = settings$.shortcutOverrides.peek()
  if (!current[id]) return
  const next = { ...current }
  delete next[id]
  settings$.shortcutOverrides.set(next)
}

/** Restore every shortcut's default chord. */
export function resetAllShortcutBindings() {
  if (Object.keys(settings$.shortcutOverrides.peek()).length === 0) return
  settings$.shortcutOverrides.set({})
}

export function setUnifiedInboxSideNavVisible(visible: boolean) {
  settings$.showUnifiedInboxInSideNav.set(visible)
}

export function setAllChatsSideNavVisible(visible: boolean) {
  settings$.showAllChatsInSideNav.set(visible)
}

export function setCalendarSideNavVisible(visible: boolean) {
  settings$.showCalendarInSideNav.set(visible)
}

export function setCalendarEnabled(enabled: boolean) {
  settings$.calendarEnabled.set(enabled)
  if (!enabled) {
    ui$.calendarOpen.set(false)
    ui$.calendarPanelOpen.set(false)
  }
}

export function setTasksEnabled(enabled: boolean) {
  settings$.tasksEnabled.set(enabled)
  // Switching the feature off takes its panel with it; the list it was on is
  // left alone, so switching back on reopens where the user was.
  if (!enabled) ui$.tasksPanelOpen.set(false)
}

/** Apply persisted settings loaded from the DB (via `app.prefsGet`). */
export function hydrateSettings(prefs: Record<string, unknown>) {
  hydrating = true
  try {
    // Theme ids are validated for existence at resolve time (resolveThemeDef
    // falls back to the default), not here, so an id can survive its custom
    // theme arriving in a later hydrate.
    const themeId = prefs[DB_KEY.themeId]
    if (typeof themeId === 'string' && themeId) settings$.themeId.set(themeId)
    const lightThemeId = prefs[DB_KEY.lightThemeId]
    if (typeof lightThemeId === 'string' && lightThemeId) settings$.lightThemeId.set(lightThemeId)
    const darkThemeId = prefs[DB_KEY.darkThemeId]
    if (typeof darkThemeId === 'string' && darkThemeId) settings$.darkThemeId.set(darkThemeId)
    if (typeof prefs[DB_KEY.themeFollowSystem] === 'boolean') {
      settings$.themeFollowSystem.set(prefs[DB_KEY.themeFollowSystem] as boolean)
    }
    const customThemes = sanitizeCustomThemes(prefs[DB_KEY.customThemes])
    if (customThemes) settings$.customThemes.set(customThemes)

    const fontFamily = sanitizeFontChoice(prefs[DB_KEY.fontFamily])
    if (fontFamily !== null) settings$.fontFamily.set(fontFamily)
    const messageFontFamily = sanitizeFontChoice(prefs[DB_KEY.messageFontFamily])
    if (messageFontFamily !== null) settings$.messageFontFamily.set(messageFontFamily)
    const fontScale = sanitizeFontScale(prefs[DB_KEY.fontScale])
    if (fontScale !== null) settings$.fontScale.set(fontScale)
    const messageFontScale = sanitizeFontScale(prefs[DB_KEY.messageFontScale], MAX_MESSAGE_FONT_SCALE)
    if (messageFontScale !== null) settings$.messageFontScale.set(messageFontScale)

    if (typeof prefs[DB_KEY.showRealAvatars] === 'boolean') {
      settings$.showRealAvatars.set(prefs[DB_KEY.showRealAvatars] as boolean)
    }
    if (typeof prefs[DB_KEY.showThreadAvatars] === 'boolean') {
      settings$.showThreadAvatars.set(prefs[DB_KEY.showThreadAvatars] as boolean)
    }
    if (typeof prefs[DB_KEY.threadPreviewLine] === 'boolean') {
      settings$.threadPreviewLine.set(prefs[DB_KEY.threadPreviewLine] as boolean)
    }

    if (typeof prefs[DB_KEY.darkMessageBodies] === 'boolean') {
      settings$.darkMessageBodies.set(prefs[DB_KEY.darkMessageBodies] as boolean)
    }

    if (typeof prefs[DB_KEY.autoFitMessages] === 'boolean') {
      settings$.autoFitMessages.set(prefs[DB_KEY.autoFitMessages] as boolean)
    }

    if (typeof prefs[DB_KEY.showUnreadAccountBadge] === 'boolean') {
      settings$.showUnreadAccountBadge.set(prefs[DB_KEY.showUnreadAccountBadge] as boolean)
    }

    const sendShortcut = prefs[DB_KEY.sendShortcut]
    if (sendShortcut === 'enter' || sendShortcut === 'mod_enter') {
      settings$.sendShortcut.set(sendShortcut)
    }

    const markAsReadAfter = prefs[DB_KEY.markAsReadAfter]
    if (typeof markAsReadAfter === 'number' && MARK_AS_READ_CHOICES.includes(markAsReadAfter)) {
      settings$.markAsReadAfter.set(markAsReadAfter)
    }
    const conversationLayout = prefs[DB_KEY.conversationLayout]
    if (conversationLayout === 'chat' || conversationLayout === 'traditional') {
      settings$.conversationLayout.set(conversationLayout)
    }
    const conversationFooter = prefs[DB_KEY.conversationFooter]
    if (conversationFooter === 'reply' || conversationFooter === 'actions' || conversationFooter === 'none') {
      settings$.conversationFooter.set(conversationFooter)
    }
    const conversationFooterActions = sanitizeConversationFooterActions(prefs[DB_KEY.conversationFooterActions])
    if (conversationFooterActions) settings$.conversationFooterActions.set(conversationFooterActions)
    const defaultReply = prefs[DB_KEY.defaultReply]
    if (defaultReply === 'reply' || defaultReply === 'all') settings$.defaultReply.set(defaultReply)
    const conversationToolbar = sanitizeConversationToolbar(prefs[DB_KEY.conversationToolbar])
    if (conversationToolbar) settings$.conversationToolbar.set(conversationToolbar)

    if (typeof prefs[DB_KEY.chatFullMessages] === 'boolean') {
      settings$.chatFullMessages.set(prefs[DB_KEY.chatFullMessages] as boolean)
    }
    if (typeof prefs[DB_KEY.chatScrollLongMessages] === 'boolean') {
      settings$.chatScrollLongMessages.set(prefs[DB_KEY.chatScrollLongMessages] as boolean)
    }

    if (typeof prefs[DB_KEY.spellCheck] === 'boolean') {
      settings$.spellCheck.set(prefs[DB_KEY.spellCheck] as boolean)
    }

    if (typeof prefs[DB_KEY.quoteReplies] === 'boolean') {
      settings$.quoteReplies.set(prefs[DB_KEY.quoteReplies] as boolean)
    }
    const composeFormat = prefs[DB_KEY.composeFormat]
    if (composeFormat === 'auto' || composeFormat === 'rich' || composeFormat === 'plain') {
      settings$.composeFormat.set(composeFormat)
    }
    const suggestContactsFrom = prefs[DB_KEY.suggestContactsFrom]
    if (suggestContactsFrom === 'everyone' || suggestContactsFrom === 'written' || suggestContactsFrom === 'none') {
      settings$.suggestContactsFrom.set(suggestContactsFrom)
    }
    if (typeof prefs[DB_KEY.encryptWhenPossible] === 'boolean') {
      settings$.encryptWhenPossible.set(prefs[DB_KEY.encryptWhenPossible] as boolean)
    }

    if (typeof prefs[DB_KEY.signature] === 'string') {
      settings$.signature.set(prefs[DB_KEY.signature] as string)
    }

    // Normalize before deduping: "News <News@example.com>" and
    // "news@example.com" are one sender to the core, so they must be one row
    // here too — duplicates would also collide as React keys in the list.
    const storedSenders = prefs[DB_KEY.remoteImageSenders]
    const remoteImageSenders = sanitizeStringArray(
      Array.isArray(storedSenders)
        ? storedSenders.map((addr) => (typeof addr === 'string' ? normalizeSenderAddr(addr) : addr))
        : storedSenders,
    )
    if (remoteImageSenders) settings$.remoteImageSenders.set(remoteImageSenders)

    const boards = sanitizeKanbanBoards(prefs[DB_KEY.kanbanBoards])
    if (boards) {
      storedKanbanBoards = true
      settings$.kanbanBoards.set(boards)
    }

    const customViews = sanitizeCustomViews(prefs[DB_KEY.customViews])
    if (customViews) settings$.customViews.set(customViews)

    const threadListWidth = prefs[DB_KEY.threadListWidth]
    if (typeof threadListWidth === 'number' && Number.isFinite(threadListWidth)) {
      settings$.threadListWidth.set(Math.min(560, Math.max(280, threadListWidth)))
    }

    const paneWidth = prefs[DB_KEY.kanbanPaneWidth]
    if (typeof paneWidth === 'number' && Number.isFinite(paneWidth)) {
      settings$.kanbanPaneWidth.set(paneWidth)
    }

    const columnWidth = prefs[DB_KEY.kanbanColumnWidth]
    if (typeof columnWidth === 'number' && Number.isFinite(columnWidth)) {
      settings$.kanbanColumnWidth.set(clampKanbanColumnWidth(columnWidth))
    }

    if (typeof prefs[DB_KEY.kanbanLockScroll] === 'boolean') {
      settings$.kanbanLockScroll.set(prefs[DB_KEY.kanbanLockScroll] as boolean)
    }

    if (typeof prefs[DB_KEY.conversationTabs] === 'boolean') {
      settings$.conversationTabs.set(prefs[DB_KEY.conversationTabs] as boolean)
    }

    const minimizedColumns = sanitizeBooleanMap(prefs[DB_KEY.kanbanMinimizedColumns])
    if (minimizedColumns) settings$.kanbanMinimizedColumns.set(minimizedColumns)

    const proxy = sanitizeProxy(prefs[DB_KEY.proxy])
    if (proxy) settings$.proxy.set(proxy)

    const hiddenSideNavAccounts = sanitizeStringArray(prefs[DB_KEY.hiddenSideNavAccounts])
    if (hiddenSideNavAccounts) settings$.hiddenSideNavAccounts.set(hiddenSideNavAccounts)
    const sideNavAccountOrder = sanitizeStringArray(prefs[DB_KEY.sideNavAccountOrder])
    if (sideNavAccountOrder) settings$.sideNavAccountOrder.set(sideNavAccountOrder)

    if (typeof prefs[DB_KEY.showUnifiedInboxInSideNav] === 'boolean') {
      settings$.showUnifiedInboxInSideNav.set(prefs[DB_KEY.showUnifiedInboxInSideNav] as boolean)
    }

    if (typeof prefs[DB_KEY.showAllChatsInSideNav] === 'boolean') {
      settings$.showAllChatsInSideNav.set(prefs[DB_KEY.showAllChatsInSideNav] as boolean)
    }

    if (typeof prefs[DB_KEY.showCalendarInSideNav] === 'boolean') {
      settings$.showCalendarInSideNav.set(prefs[DB_KEY.showCalendarInSideNav] as boolean)
    }

    if (typeof prefs[DB_KEY.tasksEnabled] === 'boolean') {
      settings$.tasksEnabled.set(prefs[DB_KEY.tasksEnabled] as boolean)
    }

    if (typeof prefs[DB_KEY.calendarEnabled] === 'boolean') {
      settings$.calendarEnabled.set(prefs[DB_KEY.calendarEnabled] as boolean)
    }

    if (typeof prefs[DB_KEY.calendarWeekNumbers] === 'boolean') {
      settings$.calendarWeekNumbers.set(prefs[DB_KEY.calendarWeekNumbers] as boolean)
    }

    const reminderLead = prefs[DB_KEY.reminderLeadMinutes]
    if (typeof reminderLead === 'number' && (reminderLead === NO_ALERT || ALERT_MINUTES.includes(reminderLead))) {
      settings$.reminderLeadMinutes.set(reminderLead)
    }

    const reminderAllDay = prefs[DB_KEY.reminderAllDayDays]
    if (
      typeof reminderAllDay === 'number' &&
      (reminderAllDay === NO_ALERT || ALL_DAY_ALERT_DAYS.includes(reminderAllDay))
    ) {
      settings$.reminderAllDayDays.set(reminderAllDay)
    }

    if (typeof prefs[DB_KEY.defaultCalendar] === 'string') {
      settings$.defaultCalendar.set(prefs[DB_KEY.defaultCalendar] as string)
    }

    if (typeof prefs[DB_KEY.inviteCalendar] === 'string') {
      settings$.inviteCalendar.set(prefs[DB_KEY.inviteCalendar] as string)
    }

    if (typeof prefs[DB_KEY.localCalendarEnabled] === 'boolean') {
      settings$.localCalendarEnabled.set(prefs[DB_KEY.localCalendarEnabled] as boolean)
    }

    if (typeof prefs[DB_KEY.autoAddInvites] === 'boolean') {
      settings$.autoAddInvites.set(prefs[DB_KEY.autoAddInvites] as boolean)
    }

    if (typeof prefs[DB_KEY.closeToTray] === 'boolean') {
      settings$.closeToTray.set(prefs[DB_KEY.closeToTray] as boolean)
    }

    if (typeof prefs[DB_KEY.showTaskbarUnreadBadge] === 'boolean') {
      settings$.showTaskbarUnreadBadge.set(prefs[DB_KEY.showTaskbarUnreadBadge] as boolean)
    }

    if (typeof prefs[DB_KEY.detectOneTimeCodes] === 'boolean') {
      settings$.detectOneTimeCodes.set(prefs[DB_KEY.detectOneTimeCodes] as boolean)
    }

    const quietHours = parseQuietHours(prefs[DB_KEY.quietHours])
    if (quietHours) settings$.quietHours.set(quietHours)

    if (typeof prefs[DB_KEY.autoUpdateCheck] === 'boolean') {
      settings$.autoUpdateCheck.set(prefs[DB_KEY.autoUpdateCheck] as boolean)
    }

    const dismissedUpdate = prefs[DB_KEY.dismissedUpdateVersion]
    if (typeof dismissedUpdate === 'string' || dismissedUpdate === null) {
      settings$.dismissedUpdateVersion.set(dismissedUpdate)
    }

    if (DB_KEY.language in prefs) {
      const language = normalizeI18nLanguage(prefs[DB_KEY.language] as string | null | undefined)
      settings$.language.set(language)
    }
    settingsRead$.set(true)

    const timeFormat = prefs[DB_KEY.timeFormat] as TimeFormat
    if (TIME_FORMATS.includes(timeFormat)) settings$.timeFormat.set(timeFormat)
    const dateFormat = prefs[DB_KEY.dateFormat] as DateFormat
    if (DATE_FORMATS.includes(dateFormat)) settings$.dateFormat.set(dateFormat)
    const firstDay = prefs[DB_KEY.firstDayOfWeek] as FirstDayOfWeek
    if (FIRST_DAYS_OF_WEEK.includes(firstDay)) settings$.firstDayOfWeek.set(firstDay)

    const shortcutOverrides = sanitizeShortcutOverrides(prefs[DB_KEY.shortcutOverrides])
    if (shortcutOverrides) settings$.shortcutOverrides.set(shortcutOverrides)

    if (typeof prefs[DB_KEY.translationTarget] === 'string') {
      settings$.translationTarget.set((prefs[DB_KEY.translationTarget] as string).trim())
    }
    if (typeof prefs[DB_KEY.translationBackend] === 'string') {
      settings$.translationBackend.set((prefs[DB_KEY.translationBackend] as string).trim())
    }
    const optedInBackends = sanitizeStringArray(prefs[DB_KEY.translationOptedInBackends])
    if (optedInBackends) settings$.translationOptedInBackends.set(optedInBackends)
  } finally {
    hydrating = false
  }
  // Re-apply once the stored theme is in: the module-load apply above ran
  // before the Wails bindings existed, so its window.setAppearance was lost,
  // and hydrating a theme identical to the current one fires no onChange.
  applyActiveTheme()
}

// Native storage owns this setting. Hydration must neither write a core pref
// nor send a native style command (which would persist a platform default).
export function hydrateTrayStyle(monochrome: boolean) {
  const previous = hydrating
  hydrating = true
  try {
    settings$.monochromeTrayIcon.set(monochrome)
  } finally {
    hydrating = previous
  }
}

// Native storage owns this setting too; see hydrateTrayStyle.
export function hydrateAppIcon(
  saved: { custom?: unknown; colour?: unknown; supported?: unknown; platform?: unknown } | null,
) {
  const previous = hydrating
  hydrating = true
  try {
    appIconSupported$.set(saved?.supported === true)
    appIconPlatform$.set(typeof saved?.platform === 'string' ? saved.platform : '')
    settings$.appIconCustom.set(saved?.custom === true)
    settings$.appIconColour.set(parseAppIconColour(saved?.colour))
  } finally {
    hydrating = previous
  }
}
