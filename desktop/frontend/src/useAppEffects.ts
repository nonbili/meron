import { discardSentDraft, discardClosedDraft } from './states/quickReply'
import { openContact } from './states/contacts'
import { externalThreadDrafts$ } from './lib/windowSession'
import { externalComposeDraft$ } from './lib/composeWindow'
import { compose$ } from './states/composeState'
import { useEffect, useRef } from 'react'
import { useValue } from '@legendapp/state/react'
import { boot } from './boot'
import { invoke } from './lib/bridge'
import { onMeronServer } from './lib/gateway'
import { tellProfileNotice } from './lib/profileNotice'
import { startGatewayPolling, watchGatewayAccounts, watchGatewayMail, watchGatewayPrefs } from './lib/gatewayPoll'
import { connectivity$, watchCoreMigration, watchCoreRestart } from './states/connectivity'
import { mediaKinds } from './components/chats/labels'
import { openNotifiedChat, watchChats } from './states/chats'
import { watchNewerSchema } from './states/newerSchema'
import { watchStoreInUse } from './states/storeInUse'
import { reloadAccounts, watchSyncEvents } from './states/sync'
import { installWindowChrome, syncWindowFrame } from './lib/windowChrome'
import { clearBulkSelection, ui$, showToast } from './states/ui'
import { mail$, loadThreads, loadThread, findLocalThread, reloadThreadCards } from './states/mail'
import { loadFolders, refreshAccountFoldersCache, inboxUnread } from './states/mailFolders'
import { openMailtoCompose, openThreadTabById, openDraftFromThreadWindow } from './states/compose'
import { accounts$, isLocalAccountId, unifiedAccounts } from './states/accounts'
import {
  isMergedAccount,
  isPeopleView,
  viewAccountId,
  viewIdOf,
  type CustomView,
  type CustomViewFolder,
} from './lib/customViews'
import { reloadCustomViews, viewFoldersOf } from './states/customViews'
import { countPeopleUnread, startPersonOver } from './states/people'
import type { Account } from './types'
import { kanban$, openCorrespondentMail } from './states/kanban'
import { setSyncError, clearSyncErrorFor } from './states/connectivity'
import {
  settingSaved,
  settings$,
  appLanguage,
  applyDocumentLanguage,
  watchSystemPreferences,
  applyThreadWindowSetting,
  setRemoteImageSender,
  SETTINGS_DB_KEYS,
  WRITE_SESSION,
} from './states/settings'
import { configurationRefresh } from './lib/configurationRefresh'
import { applyUpdateStatus, loadUpdateStatus, runUpdateCheck } from './states/update'
import { loadTranslationStatus } from './states/translation'
import type { UpdateStatus } from './lib/update'
import { folderMatches, syncFolderAndWait, useFoldersByAccount } from './lib/kanbanData'
import { boardBadgeAccountIds, boardBadgeSyncTargets } from './lib/boardUnread'
import { setTrayUnread } from './lib/trayUnread'
import i18n, { t, translationTemplate } from './lib/i18n'
import { isConnectivitySyncError } from './components/banner/connectivityBannerHelpers'

const SEARCH_DEBOUNCE_MS = 300
const PEOPLE_COUNT_DELAY_MS = 1000
const DEFAULT_RSS_SYNC_INTERVAL_MINUTES = 60
const MIN_RSS_SYNC_INTERVAL_MINUTES = 5
const MAX_RSS_SYNC_INTERVAL_MINUTES = 1440
// Long enough that a new release doesn't interrupt the first minute of use, and
// the boot sync has the network to itself.
const UPDATE_FIRST_CHECK_DELAY_MS = 30_000
const UPDATE_CHECK_INTERVAL_MS = 24 * 60 * 60 * 1000
// Matches the core's NOTIFY_POLL_INTERVAL for opted-in folders without IDLE.
const BOARD_BADGE_SYNC_INTERVAL_MS = 120_000

function badgeAccounts(accounts: Account[], showAccountBadges: boolean, boardBadgeAccounts: string) {
  if (showAccountBadges) return accounts
  const ids = new Set(boardBadgeAccounts.split('\n'))
  return accounts.filter((account) => ids.has(account.id))
}

// All of App's side effects: startup boot/sync, per-selection read-state resets,
// RSS periodic sync, native event wiring (mailto, notifications, new mail/sync),
// mailbox/thread loading, and the tray unread badge. Kept out of the component so
// App stays a layout shell.
export function useAppEffects() {
  useEffect(() => {
    tellProfileNotice()
  }, [])

  useEffect(watchChats, [])

  useEffect(() => {
    let active = true
    let changed = false
    const eventsOn = (window as any).runtime?.EventsOn
    const offDrafts = eventsOn?.('threadWindow.draftsChanged', (ids: string[]) => {
      changed = true
      const released = externalThreadDrafts$.peek().some((id) => !ids.includes(id))
      externalThreadDrafts$.set(ids)
      const threadId = ui$.selectedThread.peek()
      if (released && threadId) void loadThread(threadId).catch(console.error)
    })
    void invoke<string[]>('threadWindow.drafts')
      .then((ids) => {
        if (active && !changed) externalThreadDrafts$.set(ids)
      })
      .catch(console.error)
    void loadTranslationStatus()
    const offContact = eventsOn?.('threadWindow.openContact', (detail: { contact?: import('./types').Contact }) =>
      openContact(detail.contact),
    )
    const offCorrespondent = eventsOn?.(
      'threadWindow.openCorrespondent',
      (detail: { account_id: string; folder_id: string; email: string }) => {
        openCorrespondentMail(detail.account_id, detail.folder_id, detail.email)
      },
    )
    const offSetting = eventsOn?.('threadWindow.setSetting', (detail: { key: string; value: unknown }) => {
      applyThreadWindowSetting(detail.key, detail.value)
    })
    const offSender = eventsOn?.('threadWindow.setRemoteSender', (detail: { address: string; allowed: boolean }) => {
      setRemoteImageSender(detail.address, detail.allowed)
    })
    const offOpen = eventsOn?.('threadWindow.openDraft', (draft: import('./types').Message) => {
      void openDraftFromThreadWindow(draft)
    })
    let timer: ReturnType<typeof setTimeout>
    const offChanged = eventsOn?.('mail.windowChanged', () => {
      clearTimeout(timer)
      timer = setTimeout(() => {
        const id = ui$.selectedThread.peek()
        if (id) void loadThread(id).catch(console.error)
        void reloadThreadCards(Object.keys(kanban$.threads.peek())).catch(console.error)
        for (const account of accounts$.peek()) void refreshAccountFoldersCache(account.id, false)
      }, 100)
    })
    return () => {
      active = false
      clearTimeout(timer)
      offDrafts?.()
      offOpen?.()
      offSetting?.()
      offCorrespondent?.()
      offContact?.()
      offSender?.()
      offChanged?.()
    }
  }, [])
  useEffect(() => {
    let active = true
    let changed = false
    let publishedDrafts = ''
    const publishDrafts = () => {
      const draftIds = compose$.tabs
        .peek()
        .flatMap((tab) => (tab.compose?.draftMessageId ? [tab.compose.draftMessageId] : []))
      const next = JSON.stringify(draftIds)
      if (next === publishedDrafts) return
      publishedDrafts = next
      void invoke('composer.setMainDrafts', { draft_ids: draftIds }).catch(console.error)
    }
    publishDrafts()
    const offTabs = compose$.tabs.onChange(publishDrafts)
    const off = (window as any).runtime?.EventsOn?.('composer.draftChanged', (id: string) => {
      changed = true
      if (typeof id === 'string') externalComposeDraft$.set(id)
    })
    const offDiscard = (window as any).runtime?.EventsOn?.(
      'composer.discardDraft',
      (detail: { draft: Parameters<typeof discardSentDraft>[0]; closed?: boolean }) => {
        void (detail.closed ? discardClosedDraft(detail.draft) : discardSentDraft(detail.draft))
      },
    )
    void invoke<string>('composer.getDraft')
      .then((id) => {
        if (active && !changed && typeof id === 'string') externalComposeDraft$.set(id)
      })
      .catch(console.error)
    return () => {
      active = false
      off?.()
      offTabs()
      offDiscard?.()
    }
  }, [])
  useEffect(() => watchSystemPreferences(), [])
  useEffect(() => {
    const eventsOn = (window as any).runtime?.EventsOn
    if (typeof eventsOn !== 'function') return
    const refresh = configurationRefresh()
    const unsubscribe = eventsOn('configuration.changed', (detail?: { keys?: string[] }) => {
      void refresh.refresh(detail).catch(() => {})
    })
    return () => {
      refresh.dispose()
      if (typeof unsubscribe === 'function') unsubscribe()
    }
  }, [])
  const accounts = useValue(accounts$)
  const foldersByAccount = useFoldersByAccount()
  const selectedAccount = useValue(ui$.selectedAccount)
  const selectedFolder = useValue(ui$.selectedFolder)
  const selectedThread = useValue(ui$.selectedThread)
  const query = useValue(ui$.query)
  const searchScope = useValue(ui$.searchScope)
  const activeSearchScope = query.trim() ? searchScope : ''
  const filterMode = useValue(ui$.filterMode)
  const attachmentsOnly = useValue(ui$.attachmentsOnly)
  const activeBoardId = useValue(kanban$.activeBoardId)
  const startupSyncDone = useRef(false)
  const boardBadgeSyncRunning = useRef(false)
  const language = useValue(appLanguage)
  const showAccountBadges = useValue(settings$.showUnreadAccountBadge)
  const showTaskbarUnreadBadge = useValue(settings$.showTaskbarUnreadBadge)
  const hasViews = useValue(() => settings$.customViews.get().length > 0)
  const showBoardBadges = useValue(() => settings$.kanbanBoards.get().some((board) => board.showUnreadBadge))
  // Account badges read every account's cached folder counts, board badges only
  // those of the accounts their columns show. Joined so the effects below re-run
  // when the set changes, not on every board edit.
  const boardBadgeAccounts = useValue(() =>
    boardBadgeAccountIds(
      settings$.kanbanBoards.get(),
      unifiedAccounts().map((account) => account.id),
    ).join('\n'),
  )
  const autoUpdateCheck = useValue(settings$.autoUpdateCheck)

  useEffect(() => {
    let replaced = false
    // The labels are read once their language is loaded.
    void i18n.changeLanguage(language).then(() => {
      if (replaced) return
      void invoke('i18n.setNativeLabels', {
        language,
        trayShow: t('tray.showMeron'),
        trayHide: t('tray.hideToTray'),
        trayHideTooltip: t('tray.hideMeronTooltip'),
        trayQuit: t('tray.quitMeron'),
        trayCompose: t('composer.actions.newMessage'),
        newMessage: t('notify.newMessage'),
        newMessageCount: translationTemplate('notify.newMessageCount'),
        calendar: t('calendar.title'),
        tasks: t('tasks.title'),
        noSubject: t('notify.noSubject'),
        unknownSender: t('notify.unknownSender'),
        copyCode: t('notification.actionCopyCode'),
        chatKinds: mediaKinds(),
      }).catch(() => {})
    })
    // Reflect the resolved locale to <html lang>/dir, driving :lang() CJK glyph
    // selection (see index.css) and RTL. Synced to a paint-time cache in settings.
    applyDocumentLanguage(language)
    return () => {
      replaced = true
    }
  }, [language])

  // The backend samples the window on every resize (the webview fires at most
  // one per frame) and saves once it settles. Sampling has to keep pace: a
  // debounced sample taken after a maximise would miss the unmaximised size.
  // The reply also says whether to round the window's bottom corners (Linux,
  // while the window floats; see roundedWindowCorners in Go). GTK's state can
  // settle after the resize (tiling), so window.stateChanged asks again. A
  // first sample is taken before the first render (main.tsx).
  useEffect(() => {
    const onResize = () => {
      void syncWindowFrame().catch(() => {})
    }
    window.addEventListener('resize', onResize)
    const eventsOn = (window as any).runtime?.EventsOn
    const offStateChanged = typeof eventsOn === 'function' ? eventsOn('window.stateChanged', onResize) : null
    // The window may have changed between the pre-render sample and now (run.go
    // maximises it on DOM ready), with neither event heard yet.
    onResize()
    return () => {
      window.removeEventListener('resize', onResize)
      if (typeof offStateChanged === 'function') offStateChanged()
    }
  }, [])

  useEffect(() => installWindowChrome(), [])

  // Settled once startup has applied the accounts it read (or failed).
  const startup = useRef<Promise<void>>(Promise.resolve())
  const booted = useRef(false)
  const startApp = () => {
    startup.current = boot()
      .then((complete) => {
        booted.current = complete && !connectivity$.coreDown.peek()
      })
      .catch((error) => {
        const message = error instanceof Error ? error.message : String(error)
        console.error('App startup failed:', error)
        showToast(message, 'error')
      })
  }

  // Before boot: its first requests are the ones a store upgrade holds up.
  useEffect(() => watchCoreMigration(), [])
  useEffect(
    () =>
      watchCoreRestart(() => {
        void startup.current
          .then(() => {
            // It died while the app was starting: what was read then is missing.
            if (!booted.current) startApp()
            return startup.current
          })
          // Reading the accounts also has the core watch them for new mail again.
          .then(() => reloadAccounts([]))
          .then(() => {
            void loadThreads(false)
            void loadFolders(ui$.selectedAccount.peek(), false)
            const thread = ui$.selectedThread.peek()
            if (thread) void loadThread(thread)
          })
          .catch((error) => console.error('reload after core restart failed', error))
      }),
    [],
  )
  useEffect(() => watchNewerSchema(), [])
  useEffect(() => watchStoreInUse(), [])
  useEffect(() => watchSyncEvents(), [])

  useEffect(startApp, [])

  useEffect(() => {
    const unsubAccount = ui$.selectedAccount.onChange(() => mail$.readThreads.set({}))
    const unsubFolder = ui$.selectedFolder.onChange(() => mail$.readThreads.set({}))
    const unsubFilter = ui$.filterMode.onChange(() => mail$.readThreads.set({}))
    const unsubAttachments = ui$.attachmentsOnly.onChange(() => mail$.readThreads.set({}))
    const unsubBoard = kanban$.activeBoardId.onChange(() => mail$.readThreads.set({}))
    const unsubGlobalFilter = kanban$.globalFilter.onChange(() => mail$.readThreads.set({}))
    return () => {
      unsubAccount()
      unsubFolder()
      unsubFilter()
      unsubAttachments()
      unsubBoard()
      unsubGlobalFilter()
    }
  }, [])

  useEffect(() => {
    // Seed the folder cache of every account a badge reads, so badges show for
    // all of them — not just the selected one (which loadFolders covers). Cache-only (refresh:false), so no IMAP round-trip;
    // mail.synced keeps these fresh afterwards. Covers paused accounts too.
    for (const account of badgeAccounts(accounts, showAccountBadges, boardBadgeAccounts)) {
      void refreshAccountFoldersCache(account.id, false)
    }
  }, [showAccountBadges, boardBadgeAccounts, accounts])

  useEffect(() => {
    // Safety net: event-driven refreshes (refreshFoldersAfterFlagChange,
    // mail.synced/newMessages handlers below) can each individually miss an
    // account if their one-shot refreshAccountFoldersCache call fails silently.
    // Periodically re-seed every account's folder cache so a missed refresh
    // self-heals within one interval instead of leaving a badge stuck stale.
    const seeded = badgeAccounts(accounts, showAccountBadges, boardBadgeAccounts)
    if (seeded.length === 0) return
    const timer = window.setInterval(() => {
      for (const account of seeded) {
        void refreshAccountFoldersCache(account.id, false)
      }
    }, 60_000)
    return () => window.clearInterval(timer)
  }, [showAccountBadges, boardBadgeAccounts, accounts])

  useEffect(() => {
    // The re-seed above only recounts the local store. A board's folders get no
    // watch while it is closed, so sync them here to keep its badge current; each
    // mail.synced then refreshes the count. One at a time, like the core's poll,
    // and never over a run still going.
    if (!showBoardBadges && !hasViews) return
    const timer = window.setInterval(async () => {
      if (boardBadgeSyncRunning.current) return
      boardBadgeSyncRunning.current = true
      // A view's folders are its inbox: mail in them must turn up without the
      // view, or each folder, being opened. Local ones have no server.
      const views = settings$.customViews.peek().map((view) => ({
        showUnreadBadge: true,
        columns: view.folders.filter(({ accountId }) => !isLocalAccountId(accountId)),
      }))
      const targets = boardBadgeSyncTargets(
        [...settings$.kanbanBoards.peek(), ...views],
        mail$.foldersByAccount.peek(),
        accounts,
      )
      for (const target of targets) {
        await syncFolderAndWait(target.account_id, target.folder).catch(() => {})
      }
      boardBadgeSyncRunning.current = false
    }, BOARD_BADGE_SYNC_INTERVAL_MS)
    return () => window.clearInterval(timer)
  }, [showBoardBadges, hasViews, accounts])

  // The view on screen was edited, here or on another device: read it afresh.
  const viewDefinition = useValue(() => {
    const id = viewIdOf(ui$.selectedAccount.get())
    const view = id && settings$.customViews.get().find((item) => item.id === id)
    return view ? JSON.stringify(view) : ''
  })
  const viewFolders = useValue(() => JSON.stringify(viewFoldersOf(ui$.selectedAccount.get())))
  const shownView = useRef({ account: '', definition: '', folders: '' })
  useEffect(() => {
    const before = shownView.current
    shownView.current = { account: selectedAccount, definition: viewDefinition, folders: viewFolders }
    // Selecting a view loads it already; only a change to it is news.
    if (!viewDefinition || before.account !== selectedAccount) return
    // Its folders also change as accounts and their folder lists come and go.
    const refiled = before.folders !== viewFolders
    if (before.definition === viewDefinition && !refiled) return
    const queryOf = (definition: string) => {
      const view = definition ? (JSON.parse(definition) as CustomView) : undefined
      return JSON.stringify([view?.query ?? '', isPeopleView(view)])
    }
    const includeOf = (definition: string) =>
      JSON.stringify((definition ? (JSON.parse(definition) as CustomView) : undefined)?.include ?? [])
    const otherMail = includeOf(before.definition) !== includeOf(viewDefinition)
    // Rows picked from a folder no longer listed, or that a saved search no
    // longer matches, must not be acted on unseen. Nor are threads and people
    // each other's rows.
    if (queryOf(before.definition) !== queryOf(viewDefinition)) {
      clearBulkSelection()
      // Nor are the rows on screen its own until the new search answers, nor
      // the open conversation one it lists.
      mail$.threadsLoadedKey.set('')
      if (!kanban$.activeBoardId.peek()) ui$.selectedThread.set('')
    }
    if (refiled) {
      clearBulkSelection()
      // Nor does the open conversation stay: a filtered list keeps its row.
      const open = mail$.threads.peek().find((thread) => thread.thread_id === ui$.selectedThread.peek())
      const holds = (folders: string) =>
        (JSON.parse(folders) as CustomViewFolder[]).some(
          ({ accountId, folderId }) => accountId === open?.account_id && folderMatches(folderId, open.folder_id),
        )
      if (open && !kanban$.activeBoardId.peek() && holds(before.folders) && !holds(viewFolders)) {
        ui$.selectedThread.set('')
      }
    }
    // The core reads the view's folders from its store: wait for an edit made here.
    void settingSaved('customViews')
      .then(() => {
        if (ui$.selectedAccount.peek() !== selectedAccount) return
        if (otherMail) startPersonOver()
        return Promise.all([loadFolders(selectedAccount, false), loadThreads()])
      })
      .catch(console.error)
  }, [selectedAccount, viewDefinition, viewFolders])

  // Views that list people count their unread mail alone, which no folder tells.
  const peopleViews = useValue(() =>
    JSON.stringify(
      settings$.customViews
        .get()
        .filter(isPeopleView)
        .map(({ id, folders, groupBy, include }) => ({ id, folders, groupBy, include })),
    ),
  )
  useEffect(() => {
    const views: Pick<CustomView, 'id'>[] = JSON.parse(peopleViews)
    if (!views.length || !showAccountBadges) return
    // Folder counts come in bursts, one account after another.
    const timer = window.setTimeout(() => {
      // The core reads their folders from its store.
      void settingSaved('customViews').then(() => {
        for (const { id } of views) void countPeopleUnread(viewAccountId(id))
      })
    }, PEOPLE_COUNT_DELAY_MS)
    return () => window.clearTimeout(timer)
  }, [peopleViews, showAccountBadges, foldersByAccount])

  // The view selected can be deleted, here or on another device. Only the mail
  // view moves: an open board or calendar stays.
  const viewGone = useValue(() => {
    const id = viewIdOf(ui$.selectedAccount.get())
    return id !== '' && !settings$.customViews.get().some((view) => view.id === id)
  })
  useEffect(() => {
    if (viewGone) ui$.selectedAccount.set('unified')
  }, [viewGone])

  // The core refiles a removed account's folders in the views (park_view_account).
  const knownAccounts = useRef<string[]>([])
  useEffect(() => {
    const ids = accounts.map((account) => account.id)
    const removed = knownAccounts.current.some((id) => !ids.includes(id))
    knownAccounts.current = ids
    if (removed) void reloadCustomViews().catch(console.error)
  }, [accounts])

  useEffect(() => {
    // Folders created outside Meron (webmail, another client) only reach the store
    // through a real LIST sync, and every other refresh here is cache-only. Without
    // this, a server-side folder stays invisible until the selected account changes
    // or the app restarts. Cheap: one LIST on a pooled session, deduped in core.
    if (accounts.length === 0) return
    const listFolders = () => {
      for (const account of accounts) {
        void refreshAccountFoldersCache(account.id, true)
      }
    }
    listFolders()
    const timer = window.setInterval(listFolders, 15 * 60_000)
    return () => window.clearInterval(timer)
  }, [accounts])

  useEffect(() => {
    if (startupSyncDone.current || accounts.length === 0) return
    startupSyncDone.current = true
    for (const account of accounts) {
      if (account.paused) continue
      void invoke('mail.sync', { account_id: account.id }).catch(() => {})
    }
  }, [accounts])

  const hasAccounts = accounts.length > 0
  useEffect(() => {
    if (!onMeronServer() || !hasAccounts) return
    // The accounts as they are at each sync: editing one restarts nothing.
    const stopPolling = startGatewayPolling(() => {
      for (const account of accounts$.peek()) {
        // Feeds are fetched as often as their account says, below.
        if (account.paused || account.provider === 'rss' || account.auth_type === 'rss') continue
        void invoke('mail.sync', { account_id: account.id }).catch(() => {})
      }
    })
    const eventsOn = (window as any).runtime?.EventsOn
    const stopWatching = eventsOn
      ? watchGatewayMail(eventsOn, (accountId) => {
          const account = accounts$.peek().find((a) => a.id === accountId)
          if (!account || account.paused) return
          void invoke('mail.sync', { account_id: accountId }).catch(() => {})
        })
      : () => {}
    return () => {
      stopPolling()
      stopWatching()
    }
  }, [hasAccounts])

  // The server's days are the user's: it is told where they are, as the app
  // opens and once that changes, again after a failure.
  useEffect(() => {
    if (!onMeronServer()) return
    let told = ''
    const tell = () => {
      const zone = Intl.DateTimeFormat().resolvedOptions().timeZone
      if (document.visibilityState === 'hidden' || !zone || zone === told) return
      told = zone
      void invoke('user.setTimeZone', { time_zone: zone }).catch(() => (told = ''))
    }
    tell()
    document.addEventListener('visibilitychange', tell)
    return () => document.removeEventListener('visibilitychange', tell)
  }, [])

  // Mailboxes added, reconnected or removed on the server, from any device:
  // watched with none yet too, as the first may come from another. Read
  // once startup has applied its own read, which would otherwise land over a
  // newer one (the stream opening as the page starts asks for one).
  useEffect(() => {
    if (!onMeronServer()) return
    const eventsOn = (window as any).runtime?.EventsOn
    if (!eventsOn) return
    const stopAccounts = watchGatewayAccounts(eventsOn, (accountIds) => {
      void startup.current.then(() => reloadAccounts(accountIds))
    })
    // Settings written on another device, read as this app's other windows
    // read theirs: only the app's settings, not where each page is.
    const refresh = configurationRefresh()
    const stopPrefs = watchGatewayPrefs(
      eventsOn,
      (keys) => {
        const settings = keys ? keys.filter((key) => SETTINGS_DB_KEYS.includes(key)) : SETTINGS_DB_KEYS
        if (!settings.length) return
        void startup.current.then(() => refresh.refresh({ keys: settings })).catch(() => {})
      },
      WRITE_SESSION,
    )
    return () => {
      stopAccounts()
      stopPrefs()
      refresh.dispose()
    }
  }, [])

  useEffect(() => {
    const timers: number[] = []
    for (const account of accounts) {
      const isRSS = account.provider === 'rss' || account.auth_type === 'rss'
      if (!isRSS || account.paused) continue
      const minutes = Math.min(
        MAX_RSS_SYNC_INTERVAL_MINUTES,
        Math.max(MIN_RSS_SYNC_INTERVAL_MINUTES, account.rss_sync_interval_minutes ?? DEFAULT_RSS_SYNC_INTERVAL_MINUTES),
      )
      const timer = window.setInterval(() => {
        // A server that fetches them itself needs no asking, by every open app.
        if (ui$.system.peek()?.feeds_scheduled) return
        void invoke('mail.sync', { account_id: account.id }).catch(() => {})
      }, minutes * 60_000)
      timers.push(timer)
    }
    return () => {
      timers.forEach((timer) => window.clearInterval(timer))
    }
  }, [accounts])

  useEffect(() => {
    const eventsOn = (window as any).runtime?.EventsOn
    if (!eventsOn) return
    const offMailto = eventsOn('mailto.open', (raw: string) => {
      openMailtoCompose(raw)
    })
    return () => {
      if (typeof offMailto === 'function') offMailto()
    }
  }, [])

  // The core pushes an `error` event when it hits a condition it cannot serve
  // through — an unreachable keychain, an unopenable store. Nothing consumed it
  // before, so such a startup left the UI with no explanation and every request
  // failing on its own timeout.
  useEffect(() => {
    const eventsOn = (window as any).runtime?.EventsOn
    if (!eventsOn) return
    const offError = eventsOn('core.fatal', (detail: { message?: string } | string) => {
      const message = typeof detail === 'string' ? detail : detail?.message
      if (!message) return
      console.error('Mail engine error:', message)
      showToast(message, 'error')
    })
    return () => {
      if (typeof offError === 'function') offError()
    }
  }, [])

  // The updater's state machine lives in Go and pushes its whole status on every
  // transition, including download progress.
  useEffect(() => {
    void loadUpdateStatus()
    const eventsOn = (window as any).runtime?.EventsOn
    if (!eventsOn) return
    const offUpdate = eventsOn('update.status', (status: UpdateStatus) => {
      applyUpdateStatus(status)
    })
    return () => {
      if (typeof offUpdate === 'function') offUpdate()
    }
  }, [])

  // Background release polling. Finding an update only surfaces a banner; the
  // download never starts without the user asking for it.
  useEffect(() => {
    if (!autoUpdateCheck) return
    const first = window.setTimeout(() => void runUpdateCheck(), UPDATE_FIRST_CHECK_DELAY_MS)
    const repeat = window.setInterval(() => void runUpdateCheck(), UPDATE_CHECK_INTERVAL_MS)
    return () => {
      window.clearTimeout(first)
      window.clearInterval(repeat)
    }
  }, [autoUpdateCheck])

  useEffect(() => {
    const eventsOn = (window as any).runtime?.EventsOn
    if (!eventsOn) return
    const offNotification = eventsOn(
      'notification-clicked',
      (detail: { account?: string; threadId?: string; threadKey?: string }) => {
        const threadId = detail?.threadId || detail?.threadKey
        if (threadId && !openNotifiedChat(threadId)) {
          void openThreadTabById(threadId)
        }
      },
    )
    // An MCP client's open_message, already checked against the mailbox and
    // the client's accounts by the desktop side.
    const offMCP = eventsOn('mcp.openThread', (detail: { thread_id?: string; message_id?: string }) => {
      if (detail?.thread_id) void openThreadTabById(detail.thread_id, undefined, detail.message_id ?? '')
    })
    // Clicks from before startup finished, such as the one that launched
    // Meron, are opened by boot() instead.
    return () => {
      if (typeof offNotification === 'function') offNotification()
      if (typeof offMCP === 'function') offMCP()
    }
  }, [])

  useEffect(() => {
    if (!selectedAccount) return
    void loadFolders(selectedAccount)
  }, [selectedAccount])

  // Also keyed on the open board: loads are skipped while one is up (the mail
  // list is off screen and its rows wait for the board to close), so closing it
  // has to reload — otherwise a board visit that never touched a card leaves the
  // selection unchanged, and the list stays as stale as the visit was long.
  useEffect(() => {
    if (!selectedAccount || !selectedFolder || activeBoardId) return
    if (!query.trim()) {
      void loadThreads()
      return
    }
    const timer = window.setTimeout(() => {
      void loadThreads()
    }, SEARCH_DEBOUNCE_MS)
    return () => window.clearTimeout(timer)
  }, [selectedAccount, selectedFolder, query, activeSearchScope, filterMode, attachmentsOnly, activeBoardId])

  useEffect(() => {
    if (!selectedThread) return
    void loadThread(selectedThread)
  }, [selectedThread])

  useEffect(() => {
    // The tray mirrors INBOX unread only — that's the mail that raises new-mail
    // notifications. Other folders/labels (e.g. a "Notification" folder) carry
    // their own unread counts but must not keep the tray badge lit after the
    // inbox is read. Use the exact per-account cache that renders the sidebar;
    // launching separate folder queries here allowed a slow, stale result to
    // overwrite a newer unread event and leave the two indicators disagreeing.
    // A feed account's Inbox ("All feeds") counts every feed, filed in a folder
    // or not. The count, summed over accounts, is the macOS Dock and Windows
    // taskbar badge.
    const unread = accounts.reduce((sum, account) => sum + inboxUnread(foldersByAccount[account.id]), 0)
    setTrayUnread({ count: unread, taskbarBadge: showTaskbarUnreadBadge })
  }, [accounts, foldersByAccount, showTaskbarUnreadBadge])

  useEffect(() => {
    const eventsOn = (window as any).runtime?.EventsOn
    if (!eventsOn) return

    const refreshCurrentMailbox = async () => {
      await loadThreads(false)
    }

    // The foreground conversation can belong to an account outside the selected
    // mailbox. Hidden conversations refresh when activated, avoiding a read per
    // open tab on every sync event.
    const refreshOpenThread = (eventAccount?: string) => {
      const threadId = ui$.selectedThread.peek()
      const activeTab = compose$.tabs.peek().find((tab) => tab.id === compose$.activeTab.peek())
      if (!threadId || (activeTab && activeTab.kind !== 'thread')) return
      const threadAccount = findLocalThread(threadId)?.account_id ?? activeTab?.accountId
      if (eventAccount && threadAccount && threadAccount !== eventAccount) return
      void loadThread(threadId).catch(console.error)
    }

    // Mail sync/folder fetch failed (network down, bad creds, timeout) — surface a
    // persistent banner that clears on the next good sync. Scoped to mail only;
    // RSS/store errors use the generic `error` event and don't raise this banner.
    const offError = eventsOn(
      'mail.syncError',
      (detail: { account?: string; message?: string; outer_timeout?: boolean }) => {
        const message = detail?.message ?? 'sync failed'
        if (isConnectivitySyncError(detail?.outer_timeout)) setSyncError(detail?.account ?? null, message)
      },
    )

    // Core refused to use this account's sign-in (missing, or rejected by the
    // provider). Re-read the list so its avatar shows "needs reconnect" without
    // a restart. Watchers repeat this while they retry, so only the first one
    // for an account does anything.
    const offNeedsReconnect = eventsOn('account.needsReconnect', (detail: { account?: string }) => {
      const flagged = accounts$.get().find((account) => account.id === detail?.account)
      if (!flagged || flagged.needs_reconnect === true) return
      void invoke<{ accounts: Account[] }>('account.list')
        .then((res) => {
          if (res.accounts.length) accounts$.set(res.accounts)
        })
        .catch(console.error)
    })

    const offNew = eventsOn(
      'mail.newMessages',
      (detail: { account?: string; folder?: string; folderName?: string; count?: number }) => {
        // A successful fetch proves connectivity is back for this account.
        clearSyncErrorFor(detail?.account ?? null)
        // Let the refreshed INBOX counts drive the tray effect above. An arrival
        // may be outside INBOX or already read; forcing the tray on here can
        // leave it stuck when the refresh returns unchanged folder counts.
        // Keep the side navigation's per-account (and unified) unread badges honest for
        // *every* account, not just the selected one. get_folders recomputes unread
        // live, so this cache-only refresh picks up the new mail even when the
        // account is only visible as a Kanban column. Without it the badge stays
        // dark while the column (which falls back to counting loaded cards) shows
        // the real count. Done before the selection early-return below.
        if (detail?.account) void refreshAccountFoldersCache(detail.account, false)
        refreshOpenThread(detail?.account)
        if (detail?.account && !isMergedAccount(selectedAccount) && detail.account !== selectedAccount) return
        const folder = detail?.folderName || (detail?.folder ?? 'inbox')
        const count = detail?.count ?? 1
        showToast(`New mail in ${folder} (+${count})`)
        if (selectedAccount) void refreshCurrentMailbox().catch(console.error)
      },
    )

    const offSynced = eventsOn('mail.synced', (detail: { account?: string; folders?: boolean }) => {
      clearSyncErrorFor(detail?.account ?? null)
      // A message-only sync (no folders:true) still changes the true unread count,
      // and get_folders recomputes it live — so refresh the synced account's folder
      // cache regardless, keeping the side navigation's per-account/unified badges in
      // sync for background accounts (e.g. ones only shown as a Kanban column).
      if (detail?.account) void refreshAccountFoldersCache(detail.account, false)
      if (detail?.folders) {
        if (!detail.account || isMergedAccount(selectedAccount) || detail.account === selectedAccount) {
          void loadFolders(selectedAccount, false)
        }
      }
      refreshOpenThread(detail?.account)
      if (detail?.account && !isMergedAccount(selectedAccount) && detail.account !== selectedAccount) return
      void refreshCurrentMailbox().catch(console.error)
    })

    // The Sent copy of a message the user just sent is now cached. That adds a
    // message to its conversation — the thread card's count spans folders — so
    // the list and the open thread have to re-read. It is not a folder sync, so
    // it touches neither the folder caches nor the unread badges: sending
    // changes no unread count.
    const offSentCopy = eventsOn('mail.sentCopyCached', (detail: { account?: string }) => {
      refreshOpenThread(detail?.account)
      if (detail?.account && !isMergedAccount(selectedAccount) && detail.account !== selectedAccount) return
      void refreshCurrentMailbox().catch(console.error)
    })

    return () => {
      if (typeof offError === 'function') offError()
      if (typeof offNew === 'function') offNew()
      if (typeof offNeedsReconnect === 'function') offNeedsReconnect()
      if (typeof offSynced === 'function') offSynced()
      if (typeof offSentCopy === 'function') offSentCopy()
    }
  }, [selectedAccount, selectedFolder, query])
}
