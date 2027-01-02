import { calendar$ } from '../../states/calendar'
import { settings$, appIconSupported$ } from '../../states/settings'
import { canShowTranslateAction, isTranslationAvailable, translation$ } from '../../states/translation'
import { update$ } from '../../states/update'
import { windowChrome$ } from '../../lib/windowChrome'
import { servedToWebBrowserKnown } from '../../lib/servedToWebBrowser'
import { isMac } from '../../lib/shortcuts'
import { gatewayPushOffered$ } from '../../lib/gatewayNotifications'
import { browserNotificationsSupported } from '../../lib/webNotifications'
import { onMeronServer } from '../../lib/gateway'
import { railOffersAllChats } from '../../states/rail'
import { openProfile } from '../../lib/profileStorage'
import { offersMonochromeTrayIcon } from '../../lib/monochromeTrayIcon'
import { isWindowsPlatform } from '../../lib/platform'
import { accountsLocked, isLocalAccountId, isOAuthAccount, mailboxEditable, offersMcp } from '../../states/accounts'
import type { Account } from '../../types'

/** A Settings dialog page that isn't an account or a board. */
export type SettingsPage =
  'general' | 'messages' | 'composer' | 'rules' | 'sync' | 'profiles' | 'mcp' | 'encryption' | 'calendars'

export type SettingEntry = {
  page: SettingsPage
  /**
   * The i18n key of the row's (or group's) title. The dialog finds the row to
   * reveal by this title, so it must be the key the row renders.
   */
  titleKey: string
  /** Extra English words matched by the palette's search but not shown. */
  keywords?: string
  /** For rows the dialog shows only under some condition. Reads state with
   *  `get`, so what lists the settings follows it (useSettingEntries). */
  available?: () => boolean
}

const calendarOn = () => settings$.calendarEnabled.get()
const writableCalendar = () => calendarOn() && calendar$.calendars.get().some((calendar) => calendar.writable)

// The settings the command palette can jump to. Order is the order they appear
// in the dialog, so equally good matches list the way the pages read.
export const SETTINGS_INDEX: SettingEntry[] = [
  // General
  { page: 'general', titleKey: 'common.theme', keywords: 'appearance dark light color colour mode' },
  { page: 'general', titleKey: 'settings.language.label', keywords: 'locale translation' },
  { page: 'general', titleKey: 'settings.timeFormat.label', keywords: 'clock 12 24 hour am pm' },
  { page: 'general', titleKey: 'settings.dateFormat.label', keywords: 'day month year order iso' },
  { page: 'general', titleKey: 'settings.firstDayOfWeek.label', keywords: 'calendar start monday sunday saturday' },
  { page: 'general', titleKey: 'settings.appearance.showSenderImages', keywords: 'avatars pictures photos' },
  { page: 'general', titleKey: 'settings.appearance.showThreadAvatars', keywords: 'gravatar compact density' },
  { page: 'general', titleKey: 'settings.appearance.threadPreviewLine', keywords: 'gmail three lines snippet subject' },
  {
    page: 'general',
    titleKey: 'settings.appearance.appIconCustom',
    keywords: 'dock icon color colour',
    available: () => appIconSupported$.get(),
  },
  {
    page: 'general',
    titleKey: 'settings.appearance.appIconColour',
    keywords: 'dock icon color',
    available: () => appIconSupported$.get() && settings$.appIconCustom.get(),
  },
  {
    page: 'general',
    titleKey: 'settings.appearance.monochromeTrayIcon',
    keywords: 'tray menu bar icon',
    available: () => offersMonochromeTrayIcon(navigator.userAgent, navigator.platform ?? ''),
  },
  {
    page: 'general',
    titleKey: 'settings.appearance.showTaskbarUnreadBadge',
    keywords: 'taskbar unread badge count overlay icon',
    available: () => isWindowsPlatform(navigator.userAgent, navigator.platform ?? ''),
  },
  {
    page: 'general',
    titleKey: 'settings.macNotifications.title',
    keywords: 'alerts permission allow',
    available: () => (servedToWebBrowserKnown() ? browserNotificationsSupported() : isMac),
  },
  {
    page: 'general',
    titleKey: 'settings.gatewayPush.title',
    keywords: 'notifications push background alerts',
    available: () => gatewayPushOffered$.get(),
  },
  {
    page: 'general',
    titleKey: 'settings.quietHours.title',
    keywords: 'notifications do not disturb dnd night sleep schedule silence mute',
    available: () => !servedToWebBrowserKnown(),
  },
  { page: 'general', titleKey: 'settings.appearance.uiFont', keywords: 'typography typeface font family' },
  { page: 'general', titleKey: 'settings.appearance.textSize', keywords: 'font size scale zoom' },
  { page: 'general', titleKey: 'settings.sideNav.showUnifiedInbox', keywords: 'sidebar rail all accounts' },
  {
    page: 'general',
    titleKey: 'settings.sideNav.showAllChats',
    keywords: 'sidebar rail',
    available: railOffersAllChats,
  },
  {
    page: 'general',
    titleKey: 'settings.sideNav.showCalendar',
    keywords: 'sidebar rail',
    available: calendarOn,
  },
  { page: 'general', titleKey: 'settings.appearance.showUnreadAccountBadge', keywords: 'sidebar count' },
  { page: 'general', titleKey: 'settings.kanban.columnWidth', keywords: 'board' },
  { page: 'general', titleKey: 'settings.kanban.lockScroll', keywords: 'board' },
  { page: 'general', titleKey: 'settings.sections.network', keywords: 'proxy socks http' },
  { page: 'general', titleKey: 'shortcuts.title', keywords: 'keys bindings customize' },
  { page: 'general', titleKey: 'settings.window.closeToTray', keywords: 'quit minimize', available: () => !isMac },
  {
    page: 'general',
    titleKey: 'settings.window.integratedTitlebar',
    keywords: 'window decorations frame',
    available: () => windowChrome$.supported.get(),
  },
  {
    page: 'general',
    titleKey: 'settings.updates.autoCheck',
    keywords: 'upgrade version',
    available: () => update$.status.get().supported,
  },
  {
    page: 'general',
    titleKey: 'settings.signOut.title',
    keywords: 'log out logout sign off password session',
    available: servedToWebBrowserKnown,
  },
  { page: 'general', titleKey: 'settings.backup.fileTitle', keywords: 'export import restore' },
  { page: 'general', titleKey: 'settings.storage.usageTitle', keywords: 'disk space cache database' },
  { page: 'general', titleKey: 'settings.storage.clearTitle', keywords: 'cache disk space' },
  { page: 'general', titleKey: 'settings.sections.logs', keywords: 'sync diagnostic debug' },

  // Messages
  { page: 'messages', titleKey: 'settings.appearance.conversationLayout', keywords: 'chat traditional bubbles' },
  {
    page: 'messages',
    titleKey: 'settings.appearance.chatLongMessages',
    keywords: 'expand fold scroll full more lines',
    available: () => settings$.conversationLayout.get() === 'chat',
  },
  { page: 'messages', titleKey: 'settings.messages.markAsReadAfter', keywords: 'unread delay timer' },
  { page: 'messages', titleKey: 'settings.messages.conversationTabs', keywords: 'single one open' },
  { page: 'messages', titleKey: 'settings.appearance.darkMessageBodies', keywords: 'dark mode email html' },
  { page: 'messages', titleKey: 'settings.appearance.autoFitMessages', keywords: 'shrink wide zoom' },
  {
    page: 'messages',
    titleKey: 'settings.appearance.conversationToolbar',
    keywords: 'header buttons pinned actions archive delete star',
  },
  {
    page: 'messages',
    titleKey: 'settings.appearance.conversationFooter',
    keywords: 'quick reply box buttons toolbar action bar',
  },
  {
    page: 'messages',
    titleKey: 'settings.appearance.conversationFooterButtons',
    keywords: 'action bar customize order reply forward archive move tags',
    available: () => settings$.conversationFooter.get() === 'actions',
  },
  { page: 'messages', titleKey: 'settings.appearance.messageFont', keywords: 'typography typeface font family' },
  { page: 'messages', titleKey: 'settings.appearance.messageTextSize', keywords: 'font size scale zoom' },
  { page: 'messages', titleKey: 'tags.title', keywords: 'labels' },
  {
    page: 'messages',
    titleKey: 'settings.messages.translationBackend',
    keywords: 'translate language agent meronpan',
    available: () => isTranslationAvailable(translation$.status.get()),
  },
  {
    page: 'messages',
    titleKey: 'settings.messages.meronpan',
    keywords: 'translate translation pair',
    available: () => canShowTranslateAction(translation$.status.get()),
  },
  { page: 'messages', titleKey: 'settings.privacy.remoteSenders', keywords: 'remote images privacy tracking' },
  { page: 'messages', titleKey: 'settings.privacy.detectCodes', keywords: 'otp one-time verification 2fa' },

  // Composer
  { page: 'composer', titleKey: 'settings.composer.spellCheck', keywords: 'spelling' },
  { page: 'composer', titleKey: 'settings.composer.defaultReply', keywords: 'reply all everyone recipients' },
  { page: 'composer', titleKey: 'settings.composer.quoteReplies', keywords: 'quoted' },
  { page: 'composer', titleKey: 'settings.composer.format', keywords: 'plain rich text html default' },
  {
    page: 'composer',
    titleKey: 'settings.composer.suggestFrom',
    keywords: 'autocomplete recipients address book',
  },
  { page: 'composer', titleKey: 'settings.composer.sendMessageWith', keywords: 'enter shortcut send' },
  { page: 'composer', titleKey: 'settings.sections.signature', keywords: 'footer' },

  // Pages of their own
  { page: 'rules', titleKey: 'rules.title', keywords: 'filters automation' },
  { page: 'sync', titleKey: 'sync.title', keywords: 'devices folder syncthing dropbox icloud sync' },
  {
    page: 'profiles',
    titleKey: 'profiles.title',
    keywords: 'server switch sign in',
    available: () => openProfile() !== null,
  },
  { page: 'mcp', titleKey: 'mcp.title', keywords: 'ai assistant server', available: offersMcp },
  { page: 'encryption', titleKey: 'crypto.peers.nav', keywords: 'pgp openpgp s/mime smime keys' },
  { page: 'encryption', titleKey: 'crypto.prefs.encryptWhenPossible', keywords: 'pgp openpgp automatic default' },

  // Calendars & tasks
  { page: 'calendars', titleKey: 'settings.calendar.enable', keywords: 'events' },
  { page: 'calendars', titleKey: 'settings.tasks.enable', keywords: 'todo' },
  {
    page: 'calendars',
    titleKey: 'settings.calendar.local',
    keywords: 'local on-device hide disable',
    available: writableCalendar,
  },
  {
    page: 'calendars',
    titleKey: 'settings.calendar.defaultCalendar',
    keywords: 'new event',
    available: () => calendarOn() && calendar$.calendars.peek().some((calendar) => calendar.writable),
  },
  {
    page: 'calendars',
    titleKey: 'settings.calendar.autoAddInvites',
    keywords: 'invitation ics invite automatically unanswered',
    available: calendarOn,
  },
  {
    page: 'calendars',
    titleKey: 'settings.calendar.weekNumbers',
    keywords: 'iso week number',
    available: calendarOn,
  },
  {
    page: 'calendars',
    titleKey: 'settings.calendar.reminderLead',
    keywords: 'alert notification event',
    available: calendarOn,
  },
  {
    page: 'calendars',
    titleKey: 'settings.calendar.allDayAlert',
    keywords: 'reminder notification event',
    available: calendarOn,
  },
  {
    page: 'calendars',
    titleKey: 'settings.calendar.inviteCalendar',
    keywords: 'invitation ics invite default',
    available: writableCalendar,
  },
  {
    page: 'calendars',
    titleKey: 'settings.calendars.accounts',
    keywords: 'caldav google tasks sync nextcloud fastmail icloud',
    available: () => settings$.calendarEnabled.get() || settings$.tasksEnabled.get(),
  },
]

/** Which accounts a per-account setting applies to, as the settings page splits them. */
export type AccountKind = 'mail' | 'rss' | 'local'

export function accountKind(account: Account): AccountKind {
  if (account.provider === 'rss' || account.auth_type === 'rss') return 'rss'
  return isLocalAccountId(account.id) ? 'local' : 'mail'
}

export type AccountSettingEntry = {
  titleKey: string
  keywords?: string
  kinds: AccountKind[]
  /** For rows that depend on more than the account's kind. */
  available?: (account: Account) => boolean
}

/** Synced here from another device, where it signed in with its provider. */
const awaitsSignIn = (account: Account) => !!account.needs_reconnect && !!account.from_sync && isOAuthAccount(account)

const ALL_KINDS: AccountKind[] = ['mail', 'rss', 'local']

// Settings each account has on its own page, in page order. Listed once per
// account they apply to.
export const ACCOUNT_SETTINGS_INDEX: AccountSettingEntry[] = [
  {
    titleKey: 'settings.account.serverAccount',
    keywords: 'imap smtp host port server',
    kinds: ['mail'],
    available: (account) => account.auth_type === 'password' && !account.needs_reconnect && mailboxEditable(account),
  },
  {
    titleKey: 'settings.account.serverTitle',
    keywords: 'imap smtp host port server oauth authentication',
    kinds: ['mail'],
    available: isOAuthAccount,
  },
  {
    titleKey: 'settings.account.reconnectAccount',
    keywords: 'reauthorize reauthorise oauth sign in again',
    kinds: ['mail'],
    available: (account) =>
      mailboxEditable(account) && (isOAuthAccount(account) || !!account.needs_reconnect) && !awaitsSignIn(account),
  },
  {
    titleKey: 'sync.account.signInToFinish',
    keywords: 'reconnect oauth synced',
    kinds: ['mail'],
    available: (account) => mailboxEditable(account) && awaitsSignIn(account),
  },
  { titleKey: 'settings.account.displayName', keywords: 'rename name', kinds: ALL_KINDS },
  { titleKey: 'settings.account.senderName', keywords: 'from name', kinds: ['mail'] },
  { titleKey: 'settings.account.color', keywords: 'colour bar unified label', kinds: ALL_KINDS },
  { titleKey: 'settings.account.chatBackground', keywords: 'wallpaper', kinds: ALL_KINDS },
  { titleKey: 'settings.account.showInUnifiedInbox', kinds: ['mail', 'rss'] },
  { titleKey: 'settings.account.showInSideNav', keywords: 'sidebar rail hide', kinds: ALL_KINDS },
  { titleKey: 'settings.account.muteNotifications', keywords: 'silence', kinds: ['mail', 'rss'] },
  {
    titleKey: 'settings.account.pauseAccount',
    keywords: 'sync stop',
    kinds: ['mail', 'rss'],
    available: () => !onMeronServer(),
  },
  { titleKey: 'settings.account.syncInterval', keywords: 'refresh poll', kinds: ['rss'] },
  { titleKey: 'settings.account.rssRetention', keywords: 'articles limit delete old retention', kinds: ['rss'] },
  { titleKey: 'settings.account.folderNotifications', keywords: 'alerts', kinds: ['mail'] },
  { titleKey: 'settings.account.loadRemoteImages', keywords: 'privacy tracking', kinds: ALL_KINDS },
  { titleKey: 'settings.account.conversationView', keywords: 'html plain text', kinds: ALL_KINDS },
  { titleKey: 'settings.account.saveSentCopies', keywords: 'sent folder', kinds: ['mail'] },
  {
    titleKey: 'settings.calendar.inviteCalendar',
    keywords: 'invitation ics invite',
    kinds: ['mail'],
    available: writableCalendar,
  },
  { titleKey: 'crypto.account.title', keywords: 'pgp openpgp keys', kinds: ['mail'] },
  {
    titleKey: 'settings.sections.network',
    keywords: 'proxy socks http',
    kinds: ['mail'],
    available: () => !accountsLocked(),
  },
  { titleKey: 'settings.account.aliases', keywords: 'identities from addresses', kinds: ['mail'] },
  { titleKey: 'settings.account.composeDefaults', keywords: 'from sender alias reply-to cc bcc', kinds: ['mail'] },
  { titleKey: 'settings.sections.signature', keywords: 'footer', kinds: ['mail'] },
  { titleKey: 'settings.feeds.opmlFile', keywords: 'import export subscriptions', kinds: ['rss'] },
  { titleKey: 'settings.sections.data', keywords: 'storage backup export restore', kinds: ['local'] },
]

// Settings each chat account has on its own page.
export const CHAT_SETTINGS_INDEX: { titleKey: string; keywords?: string }[] = [
  { titleKey: 'settings.account.chatBackground', keywords: 'wallpaper' },
  { titleKey: 'settings.account.showInSideNav', keywords: 'sidebar rail hide' },
  { titleKey: 'settings.account.muteNotifications', keywords: 'silence' },
  { titleKey: 'settings.account.pauseAccount', keywords: 'sync stop' },
]

// Settings each Kanban board has on its own page.
export const BOARD_SETTINGS_INDEX: { titleKey: string; keywords?: string }[] = [
  { titleKey: 'kanban.board.name', keywords: 'rename' },
  { titleKey: 'kanban.board.background', keywords: 'wallpaper' },
  { titleKey: 'settings.appearance.showUnreadAccountBadge', keywords: 'count' },
]
