// Apart from shortcuts.ts, which the mail frame bundles: it needs no languages.
import { t } from './i18n'
import { RAIL_SHORTCUT_IDS, type RailShortcutId, type ShortcutId } from './shortcuts'

const SHORTCUT_LABEL_KEYS: Record<Exclude<ShortcutId, RailShortcutId>, string> = {
  'palette.open': 'palette.label',
  'eml.open': 'eml.open',
  'shortcuts.help': 'shortcuts.title',
  'settings.open': 'shortcuts.openSettings',
  'compose.new': 'shortcuts.compose',
  'compose.replyFull': 'shortcuts.replyFull',
  'reply.focus': 'shortcuts.focusQuickReply',
  'reply.all': 'shortcuts.replyAllFull',
  'mail.sync': 'threads.actions.syncMailbox',
  'search.thread': 'chat.searchThread',
  'search.global': 'shortcuts.searchAll',
  'view.toggle': 'shortcuts.toggleView',
  'tab.close': 'chat.closeTab',
  'thread.next': 'shortcuts.nextThread',
  'thread.prev': 'shortcuts.previousThread',
  'message.pageDown': 'shortcuts.scrollDown',
  'message.pageUp': 'shortcuts.scrollUp',
  'thread.archive': 'threads.actions.archiveThread',
  'thread.star': 'threads.actions.starThread',
  'thread.unread': 'threads.actions.markAsUnread',
  'thread.delete': 'buttons.delete',
  'thread.details': 'chat.conversationDetails',
  'thread.viewMode': 'shortcuts.toggleHtml',
  'app.quit': 'tray.quitMeron',
  'compose.link': 'shortcuts.link',
}

/** Name for a shortcut, shown in the help overlay. */
export function shortcutLabel(id: ShortcutId): string {
  const rail = (RAIL_SHORTCUT_IDS as readonly ShortcutId[]).indexOf(id)
  if (rail >= 0) return t('shortcuts.sideNavItem', { n: rail + 1 })
  return t(SHORTCUT_LABEL_KEYS[id as Exclude<ShortcutId, RailShortcutId>])
}
