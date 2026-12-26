import type { Account, SystemCheck } from './types'
import { invoke, invokeRetryingTimeout } from './lib/bridge'
import { hydrateAppIcon, hydrateSettings, hydrateTrayStyle, SETTINGS_DB_KEYS, WRITE_SESSION } from './states/settings'
import { restoreUiSession, UI_SESSION_KEYS, ui$ } from './states/ui'
import { ensureDefaultKanbanBoard, restoreKanbanSession, KANBAN_SESSION_KEYS } from './states/kanban'
import { restoreTasksSession, TASKS_SESSION_KEYS } from './states/tasks'
import { CALENDAR_SESSION_KEYS, restoreCalendarSession } from './states/calendar'
import { accounts$ } from './states/accounts'
import { CONTACTS_PREF_KEYS, restoreContacts } from './states/contacts'
import { openMailtoCompose, openThreadTabById, restoreTabSession, restoreThreadWindowDrafts } from './states/compose'
import { openNotifiedChat } from './states/chats'
import { sweepComposerFiles } from './lib/composerMedia'

// App bootstrap: load the system check, accounts, and persisted settings in
// parallel, seed the initial selection, and drain any mailto: links the OS
// handed us before the window was ready.
// Accounts and prefs retry on a timeout: the core answers them from the store,
// which a first start after an upgrade may hold for a while (migrations), and a
// window booted without them stays empty until restarted.
// Answers whether the settings could be read.
export async function boot(): Promise<boolean> {
  const [systemResult, accountResult, prefsResult, trayStyle, appIcon] = await Promise.all([
    invoke<SystemCheck>('system.check'),
    invokeRetryingTimeout<{ accounts: Account[] }>('account.list'),
    invokeRetryingTimeout<{ prefs: Record<string, unknown> }>('app.prefsGet', {
      keys: [
        ...SETTINGS_DB_KEYS,
        ...UI_SESSION_KEYS,
        ...KANBAN_SESSION_KEYS,
        ...TASKS_SESSION_KEYS,
        ...CALENDAR_SESSION_KEYS,
        ...CONTACTS_PREF_KEYS,
      ],
      // Reading our prefs is also how this window claims write ordering from
      // whatever session ran before it (see `activate_pref_session` in core).
      session: WRITE_SESSION,
    }).catch(() => null),
    invoke<{ monochrome: boolean }>('tray.getStyle').catch(() => null),
    invoke<{ custom: boolean; colour: string; supported: boolean; platform: string }>('appIcon.get').catch(() => null),
  ])
  const prefs: Record<string, unknown> = prefsResult?.prefs || {}
  hydrateSettings(prefs)
  hydrateTrayStyle(trayStyle?.monochrome ?? systemResult.tray_monochrome ?? systemResult.platform !== 'windows')
  hydrateAppIcon(appIcon)
  ui$.system.set(systemResult)
  accounts$.set(accountResult.accounts)
  restoreUiSession(prefs, accountResult.accounts)
  restoreKanbanSession(prefs)
  await restoreTasksSession(prefs)
  restoreCalendarSession(prefs)
  restoreContacts(prefs)
  ensureDefaultKanbanBoard()
  await restoreThreadWindowDrafts()
  restoreTabSession()
  // Files earlier runs staged for composers that never kept them. Fire and
  // forget, now that the tabs saved in this storage are all back.
  sweepComposerFiles()

  const pendingMailto = await invoke<unknown>('mailto.consumePending').catch(() => [])
  if (Array.isArray(pendingMailto)) {
    for (const raw of pendingMailto) {
      if (typeof raw !== 'string') continue
      openMailtoCompose(raw)
    }
  }

  // Notification clicks from before startup finished, such as the one that
  // launched Meron: opened only now that accounts are loaded. Later clicks
  // reach the 'notification-clicked' listener as events.
  const pendingClicks = await invoke<unknown>('notification.consumePendingClicks').catch(() => [])
  if (Array.isArray(pendingClicks)) {
    for (const detail of pendingClicks as { threadId?: string; threadKey?: string }[]) {
      const threadId = detail?.threadId || detail?.threadKey
      // In click order, so the last one clicked ends up selected.
      if (threadId && !openNotifiedChat(threadId)) await openThreadTabById(threadId).catch(() => {})
    }
  }
  return prefsResult !== null
}
