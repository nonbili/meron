package jp.nonbili.meron.ui

import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Settings
import jp.nonbili.meron.shared.AccountAliasParams
import jp.nonbili.meron.shared.AccountAliasesParams
import jp.nonbili.meron.shared.AccountAvatarParams
import jp.nonbili.meron.shared.AccountChatWallpaperParams
import jp.nonbili.meron.shared.AccountColorParams
import jp.nonbili.meron.shared.AccountComposeDefaultsParams
import jp.nonbili.meron.shared.AccountFlagParams
import jp.nonbili.meron.shared.AccountIdParams
import jp.nonbili.meron.shared.AccountInviteCalendarParams
import jp.nonbili.meron.shared.AccountNameParams
import jp.nonbili.meron.shared.AccountProxyParams
import jp.nonbili.meron.shared.AccountReorderParams
import jp.nonbili.meron.shared.AccountRssRetentionParams
import jp.nonbili.meron.shared.AccountRssSyncIntervalParams
import jp.nonbili.meron.shared.AccountSignatureParams
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.AddPasswordAccountParams
import jp.nonbili.meron.shared.AddRssAccountParams
import jp.nonbili.meron.shared.AppPrefsGetParams
import jp.nonbili.meron.shared.AppPrefsSetParams
import jp.nonbili.meron.shared.AutodiscoverAccountParams
import jp.nonbili.meron.shared.CertificateProtocol
import jp.nonbili.meron.shared.ExportOpmlParams
import jp.nonbili.meron.shared.MobileCommand
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.ProxyParams
import jp.nonbili.meron.shared.ProxySpec
import jp.nonbili.meron.shared.QUIET_HOURS_SETTING_KEY
import jp.nonbili.meron.shared.QuietRange
import jp.nonbili.meron.shared.RssFeedSettings
import jp.nonbili.meron.shared.SignatureSpec
import jp.nonbili.meron.shared.SyncRssParams
import jp.nonbili.meron.shared.accountSummaryIsRss
import jp.nonbili.meron.shared.encodeAppPrefValue
import jp.nonbili.meron.shared.parseAccountListResponse
import jp.nonbili.meron.shared.parseAppPrefsResponse
import jp.nonbili.meron.shared.parseAutodiscoverResponse
import jp.nonbili.meron.shared.parseOpmlExportResponse
import jp.nonbili.meron.shared.parseProxyResponse
import jp.nonbili.meron.shared.parseQuietHoursPref
import jp.nonbili.meron.shared.parseStorageUsageResponse
import jp.nonbili.meron.shared.protocol.ComposeDefaults
import jp.nonbili.meron.shared.quietHoursJson
import jp.nonbili.meron.shared.requireCoreOk
import jp.nonbili.meron.shared.sanitizeRemoteSenders
import jp.nonbili.meron.shared.untrustedCertificateProtocol
import jp.nonbili.meron.shared.withRemoteSender
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/**
 * Core reported that it refused to use this account's sign-in (missing, or
 * rejected by the provider). Take the account's reconnect state from a fresh
 * account list, so the drawer and the reconnect banner show it now — and so a
 * report that was overtaken by a reconnect, about credentials already replaced,
 * changes nothing. Watchers repeat the report while they retry; only an account
 * not yet flagged is looked up.
 */
internal fun MeronMobileState.refreshAccountReconnectState(accountId: String) {
    if (!coreLoaded || coreAccounts.none { it.id == accountId && !it.needsReconnect }) return
    scope.launch {
        runCatching {
            withContext(ioDispatcher) { parseAccountListResponse(MobileMailCommandClient(core).listAccounts()) }
        }.onSuccess { fresh ->
            if (fresh.any { it.id == accountId && it.needsReconnect }) {
                coreAccounts = coreAccounts.map { if (it.id == accountId) it.copy(needsReconnect = true) else it }
            }
        }
    }
}

/**
 * What the server says changed on this device or another: a mailbox added,
 * reconnected or removed (`gateway.accountChanged`), a setting written
 * (`gateway.prefsChanged`), or its event stream opened again
 * (`gateway.streamOpened`), any such news sent while it was down lost, so
 * both are read again, what changed in the accounts told from the list. One
 * reload at a time, as device sync's are.
 */
internal fun MeronMobileState.onGatewayEvent(
    name: String,
    detailJson: String,
) {
    if (!coreLoaded) return
    if (name == "gateway.prefsChanged") {
        // A burst of writes (a signature typed on another device, settings
        // published) is one reload, a moment after the first: one waiting
        // reads them all.
        if (serverSettingsReloadQueued) return
        serverSettingsReloadQueued = true
        scope.launch {
            delay(SERVER_SETTINGS_RELOAD_DELAY_MS)
            deviceSync.applyLock.withLock {
                serverSettingsReloadQueued = false
                reloadSettings()
            }
        }
        return
    }
    scope.launch {
        deviceSync.applyLock.withLock {
            reloadChangedAccounts(setOfNotNull(detailJson.jsonStringValue("account_id").ifEmpty { null }))
            if (name == "gateway.streamOpened") reloadSettings()
        }
    }
}

private const val SERVER_SETTINGS_RELOAD_DELAY_MS = 1_000L

internal fun MeronMobileState.applyAccounts(
    json: String,
    preferEmail: String? = null,
) {
    accountJson = json
    val parsed = parseAccountListResponse(json)
    coreAccounts = parsed
    // Account data is now in state. Mark accounts as loaded so the blocking
    // inbox loader clears even on paths that bypass listAccounts() — e.g. the
    // OAuth exchange after the custom-tab round-trip recreates the state with
    // initialAccountsLoaded=false.
    initialAccountsLoaded = true
    accountsLoading = false
    settleStartupTarget()
    val previousAccountId = selectedCoreAccountId
    selectedCoreAccountId = preferEmail?.let { wanted -> parsed.firstOrNull { it.email == wanted }?.id }
        ?: selectedCoreAccountId.takeIf(::mailSelectionExists)
        // A start screen this device no longer has gives way to the last used one.
        ?: loadLastMailAccountId(prefs).takeIf(::mailSelectionExists)
        ?: UNIFIED_ACCOUNT_ID
    if (selectedCoreAccountId != previousAccountId) {
        selectedCoreFolder = loadMailFolderForAccount(prefs, selectedCoreAccountId)
    }
    saveLastMailLocation(prefs, selectedCoreAccountId, selectedCoreFolder)
    kanbanBoards = ensureKanbanDefaults(kanbanPrefs, kanbanBoards, parsed, textLanguageTag)
    if (activeKanbanBoardId.isBlank() || kanbanBoards.none { it.id == activeKanbanBoardId }) {
        activeKanbanBoardId = kanbanBoards.firstOrNull()?.id.orEmpty()
        saveActiveKanbanBoardId(kanbanPrefs, activeKanbanBoardId)
    }
}

internal fun findOAuthResultAccount(
    accounts: List<AccountSummary>,
    previousAccountIds: Set<String>,
    provider: String,
    preferredEmail: String,
): AccountSummary? {
    val normalizedProvider = provider.trim().lowercase()
    val preferred = preferredEmail.trim()
    val providerMatches =
        accounts.filter {
            it.provider.equals(normalizedProvider, ignoreCase = true) ||
                it.authType.equals("${normalizedProvider}_oauth", ignoreCase = true)
        }
    return providerMatches.firstOrNull { it.id !in previousAccountIds }
        ?: preferred.takeIf { it.isNotBlank() }?.let { email ->
            accounts.firstOrNull { it.email.equals(email, ignoreCase = true) }
        }
        ?: providerMatches.firstOrNull()
}

internal fun MeronMobileState.listAccounts(): Job? {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        initialAccountsLoaded = true
        return null
    }
    val generation = ++accountLoadGeneration
    accountsLoading = true
    return scope.launch {
        runCatching {
            // First, as the selection applyAccounts settles can be a view.
            reloadCustomViews()
            withContext(ioDispatcher) { MobileMailCommandClient(core).listAccounts() }
        }.onSuccess {
            if (generation != accountLoadGeneration) return@onSuccess
            applyAccounts(it)
            mobileHost.syncLiveMailPush(liveMailPushEnabled)
        }.onFailure {
            if (generation != accountLoadGeneration) return@onFailure
            status = trsError("mobile.status.accountListFailed", it)
        }
        if (generation == accountLoadGeneration) {
            accountsLoading = false
            initialAccountsLoaded = true
        }
    }
}

/** Read the app-wide proxy from the core store into [MeronMobileState.appProxy]. */
internal fun MeronMobileState.loadAppProxy(): Job? {
    if (!coreLoaded) return null
    val generation = ++proxyLoadGeneration
    return scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                MobileMailCommandClient(core).getProxy()
            }
        }.onSuccess {
            if (generation == proxyLoadGeneration) appProxy = parseProxyResponse(it)
        }
    }
}

/**
 * Persist the app-wide proxy. Live IMAP sessions keep their sockets; the change
 * lands as they reconnect, which is why the status line says so rather than
 * implying an instant switch.
 */
internal fun MeronMobileState.saveAppProxy(spec: ProxySpec) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val previous = appProxy
    appProxy = spec
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                MobileMailCommandClient(core).setProxy(ProxyParams(spec))
            }
        }.onSuccess {
            status = trs(if (spec.mode == "off") "mobile.status.proxyDisabled" else "mobile.status.proxySaved")
        }.onFailure {
            appProxy = previous
            status = trsError("accounts.toast.failedToUpdateProxy", it)
        }
    }
}

// How many times a failed app-signature read is retried, and how long between.
private const val APP_SIGNATURE_LOAD_ATTEMPTS = 3
private const val APP_SIGNATURE_RETRY_DELAY_MS = 250L

/**
 * Read the app-wide signature from the core store. It shares the desktop
 * `signature` row rather than a `mobile.*` one, so the two platforms agree after
 * a backup restore.
 */
internal fun MeronMobileState.loadAppSignature(): Job? {
    if (!coreLoaded) {
        // Nothing to read and nothing coming: callers waiting on this (the
        // `mailto:` handler) must not hang, the same as initialAccountsLoaded.
        appSignatureLoaded = true
        appSignatureLoadCompletion.complete(Unit)
        return null
    }
    // A reload (after a backup restore, say) makes the value on hand stale, so
    // compose waits again — and only the newest read may answer, or a slow
    // startup response could land on top of the restored signature.
    val generation = ++appSignatureLoadGeneration
    appSignatureLoaded = false
    appSignatureLoadCompletion.complete(Unit)
    appSignatureLoadCompletion = CompletableDeferred()
    return scope.launch {
        repeat(APP_SIGNATURE_LOAD_ATTEMPTS) { attempt ->
            val response =
                try {
                    withContext(ioDispatcher) {
                        // The core reports failure in the response body rather
                        // than by throwing, so validate before accepting it.
                        requireCoreOk(
                            MobileMailCommandClient(core).getPrefs(AppPrefsGetParams(listOf(APP_SIGNATURE_SETTING_KEY))),
                        )
                    }
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (_: Throwable) {
                    null
                }
            if (generation != appSignatureLoadGeneration) return@launch
            if (response != null) {
                appSignatureHtml = parseAppPrefsResponse(response)[APP_SIGNATURE_SETTING_KEY] as? String ?: ""
                appSignatureLoaded = true
                appSignatureLoadCompletion.complete(Unit)
                return@launch
            }
            // A read can fail transiently on a cold start. Give up eventually so
            // a store that never opens cannot strand a `mailto:` link forever.
            if (attempt + 1 < APP_SIGNATURE_LOAD_ATTEMPTS) {
                delay(APP_SIGNATURE_RETRY_DELAY_MS * (attempt + 1))
            }
        }
        if (generation == appSignatureLoadGeneration) {
            appSignatureLoaded = true
            appSignatureLoadCompletion.complete(Unit)
        }
    }
}

/**
 * Read the app-wide remote-content sender allowlist from the core store. Like
 * the signature it shares the desktop row rather than a `mobile.*` one — and
 * unlike the signature nothing waits on it: a thread read before it lands shows
 * the account's own policy, and the reveal affordance with it.
 */
internal fun MeronMobileState.loadRemoteImageSenders(): Job? {
    if (!coreLoaded) return null
    val generation = ++remoteImageSendersLoadGeneration
    return scope.launch {
        runCatching { withContext(ioDispatcher) { readRemoteImageSenders() } }
            .onSuccess { stored ->
                // A write that landed while this read was in flight bumped the
                // generation: it already read the row itself, so this snapshot
                // is the older one and must not take the edit back off screen.
                if (generation == remoteImageSendersLoadGeneration) remoteImageSenders = stored
            }
    }
}

/** Read the default event alerts (timed and all-day), the calendar accepted
 *  invitations go in, and whether invitations are added unanswered, from the
 *  core store. */
internal fun MeronMobileState.loadAlertDefaults(): Job? {
    if (!coreLoaded) return null
    val generation = ++reminderLeadLoadGeneration
    return scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                val response =
                    requireCoreOk(
                        MobileMailCommandClient(core).getPrefs(
                            AppPrefsGetParams(
                                listOf(
                                    REMINDER_LEAD_SETTING_KEY,
                                    REMINDER_ALL_DAY_SETTING_KEY,
                                    DEFAULT_CALENDAR_SETTING_KEY,
                                    INVITE_CALENDAR_SETTING_KEY,
                                    AUTO_ADD_INVITES_SETTING_KEY,
                                    LOCAL_CALENDAR_SETTING_KEY,
                                ),
                            ),
                        ),
                    )
                parseAppPrefsResponse(response)
            }
        }.onSuccess { stored ->
            if (generation != reminderLeadLoadGeneration) return@onSuccess

            fun lead(
                key: String,
                allDay: Boolean,
            ): Int? = (stored[key] as? Number)?.toInt()?.takeIf { it == NO_ALERT || it in alertOptions(allDay) }
            reminderLeadMinutes = lead(REMINDER_LEAD_SETTING_KEY, false) ?: DEFAULT_ALERT_MINUTES
            reminderAllDayDays = lead(REMINDER_ALL_DAY_SETTING_KEY, true) ?: DEFAULT_ALL_DAY_ALERT_DAYS
            defaultCalendar = stored[DEFAULT_CALENDAR_SETTING_KEY] as? String ?: ""
            inviteCalendar = stored[INVITE_CALENDAR_SETTING_KEY] as? String ?: ""
            autoAddInvites = stored[AUTO_ADD_INVITES_SETTING_KEY] == true
            localCalendarEnabled = stored[LOCAL_CALENDAR_SETTING_KEY] != false
        }
    }
}

/** Read whether one-time code detection is on from the core store. */
internal fun MeronMobileState.loadDetectOneTimeCodes(): Job? {
    if (!coreLoaded) return null
    val generation = ++detectOneTimeCodesLoadGeneration
    return scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                val response =
                    requireCoreOk(
                        MobileMailCommandClient(core).getPrefs(AppPrefsGetParams(listOf(DETECT_ONE_TIME_CODES_SETTING_KEY))),
                    )
                parseAppPrefsResponse(response)
            }
        }.onSuccess { stored ->
            if (generation != detectOneTimeCodesLoadGeneration) return@onSuccess
            detectOneTimeCodes = stored[DETECT_ONE_TIME_CODES_SETTING_KEY] == true
        }
    }
}

/** Switch one-time code detection on or off. The core reads the row itself,
 *  so the next notification and the next thread read follow it. */
internal fun MeronMobileState.saveDetectOneTimeCodes(enabled: Boolean) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val previous = detectOneTimeCodes
    // Retire any read still in flight so it cannot take the edit back.
    ++detectOneTimeCodesLoadGeneration
    detectOneTimeCodes = enabled
    scope.launch {
        detectOneTimeCodesWrites.withLock {
            runCatching {
                withContext(ioDispatcher) {
                    requireCoreOk(
                        MobileMailCommandClient(core).setPref(
                            AppPrefsSetParams(DETECT_ONE_TIME_CODES_SETTING_KEY, encodeAppPrefValue(enabled)),
                        ),
                    )
                }
            }.onFailure {
                if (detectOneTimeCodes == enabled) detectOneTimeCodes = previous
                status = trsError("mobile.status.detectCodesUpdateFailed", it)
            }
        }
    }
}

/** Read the quiet-hour ranges from the core store. */
internal fun MeronMobileState.loadQuietHours(): Job? {
    if (!coreLoaded) return null
    val generation = ++quietHoursLoadGeneration
    return scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                val response =
                    requireCoreOk(
                        MobileMailCommandClient(core).getPrefs(AppPrefsGetParams(listOf(QUIET_HOURS_SETTING_KEY))),
                    )
                parseQuietHoursPref(response)
            }
        }.onSuccess { stored ->
            if (generation != quietHoursLoadGeneration) return@onSuccess
            quietHours = stored
            quietHoursLoaded = true
        }
    }
}

/** Persist the quiet-hour ranges. The core reads the row on every arrival, so
 *  the next notification follows it. */
internal fun MeronMobileState.saveQuietHours(next: List<QuietRange>) {
    if (!quietHoursLoaded) return
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    // Retire any read still in flight so it cannot take the edit back.
    ++quietHoursLoadGeneration
    quietHours = next
    scope.launch {
        quietHoursWrites.withLock {
            runCatching {
                withContext(ioDispatcher) {
                    requireCoreOk(
                        MobileMailCommandClient(core).setPref(AppPrefsSetParams(QUIET_HOURS_SETTING_KEY, next.quietHoursJson())),
                    )
                }
            }.onFailure {
                // Show what the core holds, not an earlier edit that may
                // have failed too; a later edit still in flight wins.
                if (quietHours == next) loadQuietHours()
                status = trsError("mobile.status.quietHoursUpdateFailed", it)
            }
        }
    }
}

/** Persist a default event alert; the core then has hosts reschedule. */
internal fun MeronMobileState.saveAlertDefault(
    allDay: Boolean,
    lead: Int,
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }

    fun current() = if (allDay) reminderAllDayDays else reminderLeadMinutes

    fun show(value: Int) {
        if (allDay) reminderAllDayDays = value else reminderLeadMinutes = value
    }
    val previous = current()
    // Retire any read still in flight so it cannot take the edit back.
    ++reminderLeadLoadGeneration
    show(lead)
    val key = if (allDay) REMINDER_ALL_DAY_SETTING_KEY else REMINDER_LEAD_SETTING_KEY
    scope.launch {
        alertDefaultWrites.withLock {
            runCatching {
                withContext(ioDispatcher) {
                    requireCoreOk(MobileMailCommandClient(core).setPref(AppPrefsSetParams(key, encodeAppPrefValue(lead))))
                }
            }.onFailure {
                if (current() == lead) show(previous)
                status = trsError("mobile.status.reminderLeadUpdateFailed", it)
            }
        }
    }
}

/** Choose the calendar new events start in (see [DEFAULT_CALENDAR_SETTING_KEY]). */
internal fun MeronMobileState.saveDefaultCalendar(calendar: String) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val previous = defaultCalendar
    // Retire any read still in flight so it cannot take the edit back.
    ++reminderLeadLoadGeneration
    defaultCalendar = calendar
    scope.launch {
        defaultCalendarWrites.withLock {
            runCatching {
                withContext(ioDispatcher) {
                    requireCoreOk(
                        MobileMailCommandClient(core).setPref(
                            AppPrefsSetParams(DEFAULT_CALENDAR_SETTING_KEY, encodeAppPrefValue(calendar)),
                        ),
                    )
                }
            }.onFailure {
                if (defaultCalendar == calendar) defaultCalendar = previous
                status = trsError("mobile.status.defaultCalendarUpdateFailed", it)
            }
        }
    }
}

/** Choose the synced calendar accepted invitations go in; empty for this
 *  device. The core reads the row when it files the next one. */
internal fun MeronMobileState.saveInviteCalendar(calendar: String) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val previous = inviteCalendar
    // Retire any read still in flight so it cannot take the edit back.
    ++reminderLeadLoadGeneration
    inviteCalendar = calendar
    scope.launch {
        inviteCalendarWrites.withLock {
            runCatching {
                withContext(ioDispatcher) {
                    requireCoreOk(
                        MobileMailCommandClient(core).setPref(
                            AppPrefsSetParams(INVITE_CALENDAR_SETTING_KEY, encodeAppPrefValue(calendar)),
                        ),
                    )
                }
            }.onFailure {
                if (inviteCalendar == calendar) inviteCalendar = previous
                status = trsError("mobile.status.inviteCalendarUpdateFailed", it)
            }
        }
    }
}

/** Switch adding every invitation to the calendar unanswered on or off. The
 *  core reads the row itself as each invitation downloads. */
internal fun MeronMobileState.saveAutoAddInvites(enabled: Boolean) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val previous = autoAddInvites
    // Retire any read still in flight so it cannot take the edit back.
    ++reminderLeadLoadGeneration
    autoAddInvites = enabled
    scope.launch {
        autoAddInvitesWrites.withLock {
            runCatching {
                withContext(ioDispatcher) {
                    requireCoreOk(
                        MobileMailCommandClient(core).setPref(
                            AppPrefsSetParams(AUTO_ADD_INVITES_SETTING_KEY, encodeAppPrefValue(enabled)),
                        ),
                    )
                }
            }.onFailure {
                if (autoAddInvites == enabled) autoAddInvites = previous
                status = trsError("mobile.status.autoAddInvitesUpdateFailed", it)
            }
        }
    }
}

/** Switch this device's own calendar on or off. The core leaves its events
 *  out itself, and says the calendar changed. */
internal fun MeronMobileState.saveLocalCalendarEnabled(enabled: Boolean) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val previous = localCalendarEnabled
    // Retire any read still in flight so it cannot take the edit back.
    ++reminderLeadLoadGeneration
    localCalendarEnabled = enabled
    // Off, it has no row in the filter: left unticked there, the invitations
    // only this device keeps would be hidden with no way to show them.
    if (!enabled && LOCAL_CALENDAR in hiddenCalendars) {
        hiddenCalendars = hiddenCalendars - LOCAL_CALENDAR
        saveAppStringSet(prefs, HIDDEN_CALENDARS_PREF, hiddenCalendars)
    }
    scope.launch {
        localCalendarWrites.withLock {
            runCatching {
                withContext(ioDispatcher) {
                    requireCoreOk(
                        MobileMailCommandClient(core).setPref(
                            AppPrefsSetParams(LOCAL_CALENDAR_SETTING_KEY, encodeAppPrefValue(enabled)),
                        ),
                    )
                }
            }.onFailure {
                if (localCalendarEnabled == enabled) localCalendarEnabled = previous
                status = trsError("mobile.status.localCalendarUpdateFailed", it)
            }
        }
    }
}

/** The allowlist as the core store holds it, normalized. Runs on [ioDispatcher]. */
private suspend fun MeronMobileState.readRemoteImageSenders(): List<String> {
    val response =
        requireCoreOk(
            MobileMailCommandClient(core).getPrefs(AppPrefsGetParams(listOf(REMOTE_IMAGE_SENDERS_SETTING_KEY))),
        )
    val stored = parseAppPrefsResponse(response)[REMOTE_IMAGE_SENDERS_SETTING_KEY]
    return sanitizeRemoteSenders((stored as? List<*>).orEmpty().filterIsInstance<String>())
}

/**
 * Allow (or stop allowing) remote content from one sender. Unlike an account's
 * "load remote images" toggle this is additive and app-wide: mail from [addr]
 * loads its remote content in every account.
 *
 * The core resolves the allowlist as it bakes a body, so messages already on
 * screen are re-gated by the reader rather than by a re-read of the thread.
 */
internal fun MeronMobileState.setRemoteImageSender(
    addr: String,
    allowed: Boolean,
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val optimistic = withRemoteSender(remoteImageSenders, addr, allowed)
    if (optimistic == remoteImageSenders) return
    // Show the change at once; the write below decides what it really becomes.
    remoteImageSenders = optimistic
    scope.launch {
        // The row holds the whole list, so the edit is applied to what the store
        // actually has rather than to the snapshot this state happened to be
        // showing: a startup read that has not landed yet would otherwise write
        // an allowlist with every stored sender missing from it, and two edits
        // in quick succession would each drop the other's. The lock keeps the
        // read and the write it feeds one step, so those cases serialize.
        remoteImageSendersWrites.withLock {
            runCatching {
                withContext(ioDispatcher) {
                    val updated = withRemoteSender(readRemoteImageSenders(), addr, allowed)
                    requireCoreOk(
                        MobileMailCommandClient(core).setPref(
                            AppPrefsSetParams(REMOTE_IMAGE_SENDERS_SETTING_KEY, encodeAppPrefValue(updated)),
                        ),
                    )
                    updated
                }
            }.onSuccess { updated ->
                // Retire any read still in flight: this write knows the row.
                ++remoteImageSendersLoadGeneration
                remoteImageSenders = updated
            }.onFailure {
                // Undo this edit alone, against the list as it stands now — a
                // blanket restore of the pre-edit snapshot would take back the
                // edits that succeeded in between.
                remoteImageSenders = withRemoteSender(remoteImageSenders, addr, !allowed)
                status = trsError("mobile.status.remoteContentUpdateFailed", it)
            }
        }
    }
}

internal fun MeronMobileState.invalidateBackupReloads() {
    ++accountLoadGeneration
    ++proxyLoadGeneration
    ++appSignatureLoadGeneration
    ++remoteImageSendersLoadGeneration
    ++reminderLeadLoadGeneration
    ++detectOneTimeCodesLoadGeneration
    ++quietHoursLoadGeneration
    quietHoursLoaded = false
    accountsLoading = false
    appSignatureLoaded = false
    appSignatureLoadCompletion.complete(Unit)
    appSignatureLoadCompletion = CompletableDeferred()
}

internal suspend fun MeronMobileState.awaitAppSignatureLoaded() {
    while (!appSignatureLoaded) {
        appSignatureLoadCompletion.await()
    }
}

/** Persist the app-wide signature. Drafts already open keep what they carry. */
internal fun MeronMobileState.saveAppSignature(html: String) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val previous = appSignatureHtml
    appSignatureHtml = html
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                // The core answers a failed write with an error body rather
                // than by throwing: unchecked, the editor would show the new
                // signature until the next read put the old one back.
                requireCoreOk(
                    MobileMailCommandClient(core).setPref(AppPrefsSetParams(APP_SIGNATURE_SETTING_KEY, encodeAppPrefValue(html))),
                )
            }
        }.onFailure {
            appSignatureHtml = previous
            status = trsError("mobile.status.signatureUpdateFailed", it)
        }
    }
}

/** Point one account at the app-wide signature, at none, or at its own. */
internal fun MeronMobileState.saveAccountSignature(
    account: AccountSummary,
    spec: SignatureSpec?,
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                requireCoreOk(MobileMailCommandClient(core).setAccountSignature(AccountSignatureParams(account.id, spec)))
            }
        }.onSuccess {
            listAccounts()
        }.onFailure {
            status = trsError("mobile.status.signatureUpdateFailed", it)
        }
    }
}

/** Set or clear (blank) the colour marking an account's rows in mixed lists. */
internal fun MeronMobileState.saveAccountColor(
    account: AccountSummary,
    color: String,
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    // Shown at once; the account list the core returns confirms it, or the
    // failure puts the previous colour back.
    val previous = coreAccounts
    coreAccounts = coreAccounts.map { if (it.id == account.id) it.copy(color = color) else it }
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                client.setAccountColor(AccountColorParams(account.id, color))
                client.listAccounts()
            }
        }.onSuccess {
            applyAccounts(it)
        }.onFailure {
            coreAccounts = previous
            status = trsError("mobile.status.accountSettingsFailed", it)
        }
    }
}

/** Choose the calendar one account's accepted invitations go in: a synced
 *  calendar's id, "" for this device, or null to follow the app-wide choice. */
internal fun MeronMobileState.saveAccountInviteCalendar(
    account: AccountSummary,
    calendar: String?,
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val previous = coreAccounts
    coreAccounts = coreAccounts.map { if (it.id == account.id) it.copy(inviteCalendar = calendar) else it }
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                requireCoreOk(client.setAccountInviteCalendar(AccountInviteCalendarParams(account.id, calendar)))
                client.listAccounts()
            }
        }.onSuccess {
            applyAccounts(it)
        }.onFailure {
            coreAccounts = previous
            status = trsError("mobile.status.inviteCalendarUpdateFailed", it)
        }
    }
}

/** Set the From, Reply-To, Cc and Bcc [account]'s new mail starts with. */
internal fun MeronMobileState.saveAccountComposeDefaults(
    account: AccountSummary,
    defaults: ComposeDefaults,
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val chosen = defaults.takeUnless { it == ComposeDefaults() }
    val shown = coreAccounts.firstOrNull { it.id == account.id }?.composeDefaults
    if (chosen == shown) return

    fun show(value: ComposeDefaults?) {
        coreAccounts = coreAccounts.map { if (it.id == account.id) it.copy(composeDefaults = value) else it }
    }
    if (account.id !in savedComposeDefaults) savedComposeDefaults[account.id] = shown
    val generation = ++composeDefaultsGeneration
    show(chosen)
    scope.launch {
        composeDefaultsWrites.withLock {
            val client = MobileMailCommandClient(core)
            val params =
                AccountComposeDefaultsParams(
                    account.id,
                    from = defaults.from,
                    replyTo = defaults.replyTo,
                    cc = defaults.cc,
                    bcc = defaults.bcc,
                )
            val saved = runCatching { withContext(ioDispatcher) { requireCoreOk(client.setAccountComposeDefaults(params)) } }
            if (saved.isSuccess) savedComposeDefaults[account.id] = chosen
            saved.onFailure {
                // Unless a later edit is already shown.
                if (coreAccounts.firstOrNull { it.id == account.id }?.composeDefaults == chosen) show(savedComposeDefaults[account.id])
                status = trsError("accounts.toast.failedToUpdateComposeDefaults", it)
            }
            if (generation == composeDefaultsGeneration) savedComposeDefaults.clear()
        }
    }
}

/** Sets how many articles an RSS account's feeds keep unless they set their
 *  own (0 keeps all). The core applies it at once and says what it removed. */
internal fun MeronMobileState.saveAccountRssRetention(
    account: AccountSummary,
    limit: Long,
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val previous = account.rssRetentionLimit
    if (limit == previous) return
    val widens = previous > 0 && (limit == 0L || limit > previous)
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                val removed = client.setAccountRssRetention(AccountRssRetentionParams(account.id, limit))
                removed to client.listAccounts()
            }
        }.onSuccess { (removed, accounts) ->
            applyAccounts(accounts)
            if (removed > 0) {
                status = trs("settings.account.rssRetentionRemoved", mapOf("count" to removed))
                reloadVisibleMailboxFor(account.id, "")
                refreshKanbanColumnsForAccount(account.id)
                refreshOpenThreadFor(account.id)
            }
            // Entries removed under the old limit may come back: fetch them now.
            if (widens) {
                runCatching {
                    withContext(ioDispatcher) {
                        requireCoreOk(MobileMailCommandClient(core).syncRss(SyncRssParams(accountId = account.id)))
                    }
                }.onFailure {
                    if (it is CancellationException) throw it
                    Log.w("MailLoad", "RSS sync after retention change failed account=${account.id}", it)
                }.onSuccess {
                    reloadVisibleMailboxFor(account.id, "")
                    refreshKanbanColumnsForAccount(account.id)
                    refreshOpenThreadFor(account.id)
                }
            }
        }.onFailure {
            if (it is CancellationException) throw it
            status = trsError("settings.account.rssRetentionFailed", it)
        }
    }
}

/** Point one account at its own proxy, at the app-wide one, or at none. */
internal fun MeronMobileState.saveAccountProxy(
    account: AccountSummary,
    spec: ProxySpec,
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                MobileMailCommandClient(core).setAccountProxy(AccountProxyParams(account.id, spec))
            }
        }.onSuccess {
            listAccounts()
            status = trs("mobile.status.proxySaved")
        }.onFailure {
            status = trsError("accounts.toast.failedToUpdateProxy", it)
        }
    }
}

/**
 * Save an existing account's servers. The password is deliberately absent from
 * the request unless the user typed a new one: the core reads an omitted
 * `password` as "keep the stored credential", so changing a port never costs
 * the account its login.
 *
 * A certificate the server cannot prove is offered for pinning here rather than
 * dead-ending, exactly as the sync and send paths do — but against the *edited*
 * endpoint, since the save failed and the stored account still names the old one.
 */
internal fun MeronMobileState.saveAccountServerSettings(
    account: AccountSummary,
    draft: ServerSettingsDraft,
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val params =
        AddPasswordAccountParams(
            email = account.email,
            displayName = account.displayName,
            senderName = account.senderName,
            imapHost = draft.imapHost,
            imapPort = draft.imapPort,
            smtpHost = draft.smtpHost,
            smtpPort = draft.smtpPort,
            username = draft.username.ifBlank { account.email },
            password = draft.password,
            tls = draft.imapSecurity == MailSecurity.TLS,
            starttls = draft.imapSecurity == MailSecurity.STARTTLS,
            smtpTls = draft.smtpSecurity == MailSecurity.TLS,
            smtpStarttls = draft.smtpSecurity == MailSecurity.STARTTLS,
            certPin = draft.certPin,
            smtpCertPin = draft.smtpCertPin,
        )
    status = trs("mobile.status.savingServerSettings")
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                client.addPasswordAccount(params)
                client.listAccounts()
            }
        }.onSuccess {
            applyAccounts(it, preferEmail = account.email)
            errorBanner = null
            syncError = null
            status = trs("mobile.status.serverSettingsSaved")
            syncCoreThreads(accountOverride = account.id, folderOverride = INBOX_FOLDER, syncFirst = true)
        }.onFailure { failure ->
            val message = failure.message ?: trs("mobile.status.serverSettingsSaveFailed")
            if (untrustedCertificateProtocol(message) != null &&
                shouldPromptForNewCertificate(params, message)
            ) {
                showTypedServerCertificate(
                    accountId = account.id,
                    imapHost = draft.imapHost,
                    imapPort = draft.imapPort,
                    imapSecurity = draft.imapSecurity,
                    smtpHost = draft.smtpHost,
                    smtpPort = draft.smtpPort,
                    smtpSecurity = draft.smtpSecurity,
                    proxy = account.proxy,
                    retry = PendingCertificateRetry.ServerSettings(account.id, draft),
                    message = message,
                )
            } else {
                errorBanner = message
                status = withReason(trs("mobile.status.serverSettingsSaveFailed"), failure.message) { key, args -> trs(key, args) }
            }
        }
    }
}

internal fun MeronMobileState.loadStorageUsage(showStatus: Boolean = false) {
    if (!coreLoaded) return
    scope.launch {
        storageBusy = true
        runCatching {
            withContext(ioDispatcher) {
                MobileMailCommandClient(core).storageUsage()
            }
        }.onSuccess {
            storageUsage = parseStorageUsageResponse(it)
            if (showStatus) status = trs("mobile.status.storageUsageLoaded")
        }.onFailure {
            if (showStatus) status = trsError("mobile.status.storageUsageFailed", it)
        }
        storageBusy = false
    }
}

internal fun MeronMobileState.clearStorageCache() {
    if (!storageClearConfirming) {
        storageClearConfirming = true
        status = trs("mobile.status.tapClearCacheAgain")
        return
    }
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    storageClearConfirming = false
    scope.launch {
        storageBusy = true
        runCatching {
            withContext(ioDispatcher) {
                MobileMailCommandClient(core).clearStorageCache()
            }
        }.onSuccess {
            storageUsage = parseStorageUsageResponse(it)
            status = trs("mobile.status.cacheCleared")
        }.onFailure {
            status = trsError("mobile.status.clearCacheFailed", it)
        }
        storageBusy = false
    }
}

internal fun MeronMobileState.addPasswordAccount() {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    if (mailServersFixed) {
        // The server knows its own mail servers, and refuses any other.
        addPasswordAccount(
            AddPasswordAccountParams(
                email = email.trim(),
                displayName = displayName.trim(),
                senderName = senderName.trim(),
                imapHost = "",
                imapPort = 0,
                smtpHost = "",
                smtpPort = 0,
                username = email.trim(),
                password = password,
            ),
        )
        return
    }
    addPasswordAccount(
        AddPasswordAccountParams(
            email = email.trim(),
            displayName = displayName.trim(),
            senderName = senderName.trim(),
            imapHost = host.trim(),
            imapPort = imapPort.trim().toIntOrNull() ?: 993,
            smtpHost = smtpHost.trim(),
            smtpPort = smtpPort.trim().toIntOrNull() ?: 465,
            username = username.trim().ifBlank { email.trim() },
            password = password,
            tls = imapSecurity == MailSecurity.TLS,
            starttls = imapSecurity == MailSecurity.STARTTLS,
            smtpTls = smtpSecurity == MailSecurity.TLS,
            smtpStarttls = smtpSecurity == MailSecurity.STARTTLS,
        ),
    )
}

/**
 * Create the account described by [params].
 *
 * A server whose certificate cannot be validated — a local Proton Mail Bridge
 * serves a self-signed CA certificate as its leaf — is offered for pinning
 * instead of dead-ending on the handshake error, which is what setup used to do:
 * the banner named a TLS failure the user had no way to act on, so such an
 * account simply could not be added on this device. Accepting re-enters here
 * with the pin attached, since there is no stored account to write it to yet.
 */
internal fun MeronMobileState.addPasswordAccount(params: AddPasswordAccountParams) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    status = trs("mobile.status.addingPasswordAccount")
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                client.addPasswordAccount(params)
                client.listAccounts()
            }
        }.onSuccess {
            applyAccounts(it, preferEmail = params.email)
            resetPasswordAccountForm()
            screen = Screen.Mail
            errorBanner = null
            certPrompt = null
            status = trs("mobile.status.accountAdded", mapOf("account" to params.email))
            syncCoreThreads(accountOverride = selectedCoreAccountId, folderOverride = INBOX_FOLDER, syncFirst = true)
        }.onFailure { failure ->
            val message = failure.message ?: trs("mobile.status.addAccountFailed")
            if (untrustedCertificateProtocol(message) != null &&
                shouldPromptForNewCertificate(params, message)
            ) {
                showTypedServerCertificate(
                    accountId = mailAccountId(params.email),
                    imapHost = params.imapHost,
                    imapPort = params.imapPort,
                    imapSecurity = mailSecurityOf(params.tls, params.starttls ?: false),
                    smtpHost = params.smtpHost,
                    smtpPort = params.smtpPort,
                    smtpSecurity = mailSecurityOf(params.smtpTls ?: true, params.smtpStarttls ?: false),
                    // A reconnect is checked through the proxy the account has.
                    proxy = coreAccounts.find { it.id == mailAccountId(params.email) }?.proxy ?: ProxySpec.followApp,
                    retry = PendingCertificateRetry.AddAccount(mailAccountId(params.email), params),
                    message = message,
                )
            } else {
                errorBanner = message
                status = withReason(trs("mobile.status.addAccountFailed"), failure.message) { key, args -> trs(key, args) }
            }
        }
    }
}

/**
 * The id the core mints for a mail address, so a prompt raised before the
 * account exists still names the account it will become. Mirrors `accountID`
 * in the bridge: the normalized address, used verbatim.
 */
internal fun mailAccountId(email: String): String = email.trim().lowercase()

/**
 * Whether a certificate failure is worth prompting about, or is the *same*
 * refusal we already pinned for. Retrying a pin that did not help would
 * otherwise loop the prompt forever.
 */
private fun shouldPromptForNewCertificate(
    params: AddPasswordAccountParams,
    message: String,
): Boolean =
    when (untrustedCertificateProtocol(message)) {
        CertificateProtocol.SMTP -> params.smtpCertPin == null
        else -> params.certPin == null
    }

// Clear the password setup form when its account is added and whenever a fresh
// setup starts, so an account never inherits the previous server, ports and
// security modes -- a sticky "touched" flag would otherwise keep autodiscovery
// and port edits from correcting a hand-picked mode.
internal fun MeronMobileState.resetPasswordAccountForm() {
    email = ""
    username = ""
    usernameTouched = false
    password = ""
    displayName = ""
    senderName = ""
    host = ""
    hostTouched = false
    imapPort = "993"
    imapPortTouched = false
    imapSecurity = MailSecurity.TLS
    imapSecurityTouched = false
    smtpHost = ""
    smtpHostTouched = false
    smtpPort = "465"
    smtpPortTouched = false
    smtpSecurity = MailSecurity.TLS
    smtpSecurityTouched = false
    lastAutodiscoverEmail = ""
    passwordAutodiscoverGeneration += 1
    passwordServerSettingsOpen = false
}

internal fun MeronMobileState.autodiscoverPasswordAccount(auto: Boolean = false) {
    if (mailServersFixed) return
    val emailValue = email.trim()
    if (!emailValue.contains('@') || emailValue.endsWith('@')) {
        // Don't nag while the user is still typing the address.
        if (!auto) status = trs("mobile.status.enterEmailFirst")
        return
    }
    // The on-blur trigger fires whenever focus leaves the email field; skip the
    // lookup unless the address actually changed since the last attempt.
    if (auto && emailValue.equals(lastAutodiscoverEmail, ignoreCase = true)) return
    lastAutodiscoverEmail = emailValue
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    passwordAutodiscoverGeneration += 1
    val requestGeneration = passwordAutodiscoverGeneration
    status = trs("accounts.discovery.lookingUp")
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                parseAutodiscoverResponse(client.autodiscoverAccount(AutodiscoverAccountParams(emailValue)))
            }
        }.onSuccess { discovered ->
            if (
                requestGeneration != passwordAutodiscoverGeneration ||
                !email.trim().equals(emailValue, ignoreCase = true)
            ) {
                return@onSuccess
            }
            val discoveredImapPort = discovered.imapPort.takeIf { discovered.imapHost.isNotBlank() } ?: 0
            val discoveredSmtpPort = discovered.smtpPort.takeIf { discovered.smtpHost.isNotBlank() } ?: 0
            val imapSelection =
                mailServerSelectionAfterDiscovery(
                    imapPort,
                    imapSecurity,
                    imapSecurityTouched,
                    hostTouched,
                    imapPortTouched,
                    discoveredImapPort,
                    preserveUserSettings = auto,
                    discoveredSecurity = mailSecurityFromDiscovery(discovered.imapSecurity),
                )
            val smtpSelection =
                mailServerSelectionAfterDiscovery(
                    smtpPort,
                    smtpSecurity,
                    smtpSecurityTouched,
                    smtpHostTouched,
                    smtpPortTouched,
                    discoveredSmtpPort,
                    preserveUserSettings = auto,
                    discoveredSecurity = mailSecurityFromDiscovery(discovered.smtpSecurity),
                )
            if ((!auto || !hostTouched) && discovered.imapHost.isNotBlank()) {
                host = discovered.imapHost
                if (!auto) hostTouched = false
            }
            imapPort = imapSelection.port
            imapSecurity = imapSelection.security
            if (!auto && discoveredServerIsComplete(discovered.imapHost, discovered.imapPort)) {
                imapPortTouched = false
                imapSecurityTouched = false
            }
            if ((!auto || !smtpHostTouched) && discovered.smtpHost.isNotBlank()) {
                smtpHost = discovered.smtpHost
                if (!auto) smtpHostTouched = false
            }
            smtpPort = smtpSelection.port
            smtpSecurity = smtpSelection.security
            if (!auto && discoveredServerIsComplete(discovered.smtpHost, discovered.smtpPort)) {
                smtpPortTouched = false
                smtpSecurityTouched = false
            }
            // Not over a name typed by hand, unless the lookup was asked for.
            if (discovered.username.isNotBlank() && (!auto || !usernameTouched)) username = discovered.username
            status =
                when {
                    // Google and Microsoft mostly refuse passwords: point to
                    // their sign-in buttons above the form.
                    discovered.signIn.isNotBlank() -> {
                        val provider = if (discovered.signIn == "outlook") "accounts.providers.outlookName" else "accounts.providers.googleName"
                        trs("accounts.discovery.signInInstead", mapOf("provider" to trs(provider)))
                    }

                    discovered.appPasswordProvider.isNotBlank() -> {
                        trs(
                            "mobile.ios.settingsFoundUseAppPassword",
                            mapOf("provider" to discovered.providerName.ifBlank { discovered.appPasswordProvider }),
                        )
                    }

                    discovered.source == "guess" -> {
                        passwordServerSettingsOpen = true
                        trs("mobile.status.settingsGuessed")
                    }

                    else -> {
                        discovered.providerName.takeIf { it.isNotBlank() }?.let { trs("mobile.ios.settingsFoundForProvider", mapOf("provider" to it)) }
                            ?: trs("mobile.ios.settingsFound")
                    }
                }
        }.onFailure {
            if (
                requestGeneration != passwordAutodiscoverGeneration ||
                !email.trim().equals(emailValue, ignoreCase = true)
            ) {
                return@onFailure
            }
            passwordServerSettingsOpen = true
            status = trsError("mobile.status.settingsLookupFailed", it)
        }
    }
}

/** The security mode the core reports for a discovered server, if any. */
internal fun mailSecurityFromDiscovery(security: String): MailSecurity? =
    when (security) {
        "tls" -> MailSecurity.TLS
        "starttls" -> MailSecurity.STARTTLS
        "none" -> MailSecurity.NONE
        else -> null
    }

internal fun mailSecurityForPort(port: Int): MailSecurity =
    when (port) {
        25, 143, 587 -> MailSecurity.STARTTLS
        3143, 3587 -> MailSecurity.NONE
        else -> MailSecurity.TLS
    }

internal fun mailSecurityAfterPortEdit(
    current: MailSecurity,
    touched: Boolean,
    portText: String,
): MailSecurity {
    if (touched) return current
    val port = portText.toIntOrNull()?.takeIf { it > 0 } ?: return current
    return mailSecurityForPort(port)
}

internal data class MailServerSelection(
    val port: String,
    val security: MailSecurity,
)

internal fun discoveredServerIsComplete(
    host: String,
    port: Int,
): Boolean = host.isNotBlank() && port > 0

internal fun mailServerSelectionAfterDiscovery(
    currentPort: String,
    currentSecurity: MailSecurity,
    securityTouched: Boolean,
    hostTouched: Boolean,
    portTouched: Boolean,
    discoveredPort: Int,
    preserveUserSettings: Boolean = true,
    discoveredSecurity: MailSecurity? = null,
): MailServerSelection =
    if ((preserveUserSettings && (hostTouched || portTouched)) || discoveredPort <= 0) {
        MailServerSelection(currentPort, currentSecurity)
    } else {
        MailServerSelection(
            discoveredPort.toString(),
            if (preserveUserSettings && securityTouched) {
                currentSecurity
            } else {
                discoveredSecurity ?: mailSecurityForPort(discoveredPort)
            },
        )
    }

internal fun MeronMobileState.addRssAccount(settings: RssFeedSettings? = null) {
    if (rssAccountAdding) return
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    rssAccountAdding = true
    status = trs("mobile.status.addingRssAccount")
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                client.addRssAccount(
                    AddRssAccountParams(feedUrl = rssFeedUrl.trim(), displayName = rssDisplayName.trim(), settings = settings),
                )
                client.listAccounts()
            }
        }.onSuccess { json ->
            rssAccountAdding = false
            val parsedNew = parseAccountListResponse(json)
            val oldIds = coreAccounts.map { it.id }.toSet()
            val newRssAccount = parsedNew.firstOrNull { it.id !in oldIds && accountSummaryIsRss(it) }
            if (newRssAccount != null) {
                // Switch away from Unified before publishing the refreshed account
                // list, so effects observing coreAccounts load the new RSS mailbox.
                selectCoreMailbox(newRssAccount.id, INBOX_FOLDER)
            }
            applyAccounts(json)
            rssDisplayName = ""
            rssFeedUrl = ""
            screen = Screen.Mail
            status = trs("mobile.status.rssAccountAdded")
            syncCoreThreads(
                accountOverride = selectedCoreAccountId,
                folderOverride = INBOX_FOLDER,
                syncFirst = settings?.fetchFullArticle == true,
                successStatus = trs("mobile.status.rssAccountAdded"),
            )
        }.onFailure {
            rssAccountAdding = false
            status = trsError("mobile.status.addRssFailed", it)
        }
    }
}

internal fun nextRssAccountDisplayName(accounts: List<AccountSummary>): String {
    val names =
        accounts
            .filter(::accountSummaryIsRss)
            .map {
                it.displayName
                    .ifBlank { it.email }
                    .trim()
                    .lowercase()
            }.toSet()
    var suffix = 0
    while (true) {
        val candidate = if (suffix == 0) "RSS" else "RSS$suffix"
        if (candidate.lowercase() !in names) return candidate
        suffix += 1
    }
}

internal fun MeronMobileState.exportOpmlForSelectedAccount() {
    val accountId = selectedCoreAccountId
    if (isMergedAccount(accountId) || accountId.isBlank()) {
        status = trs("mobile.status.selectRssAccountFirst")
        return
    }
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                MobileMailCommandClient(core).exportOpml(ExportOpmlParams(accountId = accountId))
            }
        }.onSuccess {
            val opml = parseOpmlExportResponse(it)
            if (opml.isBlank()) {
                status = trs("mobile.status.noOpmlToExport")
            } else {
                pendingOpmlExport = opml
                launchOpmlExport("meron-feeds.opml")
            }
        }.onFailure {
            status = trsError("mobile.status.opmlExportFailed", it)
        }
    }
}

internal fun MeronMobileState.saveAccountSettings(
    account: AccountSummary,
    displayName: String,
    senderName: String,
    avatarUrl: String,
    wallpaperPresetId: String,
    loadRemoteImages: Boolean,
    conversationHtml: Boolean,
    includedInUnified: Boolean,
    muted: Boolean,
    paused: Boolean,
    rssSyncIntervalMinutes: Int,
    aliasesText: String,
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val aliases =
        aliasesText
            .lineSequence()
            .map { it.trim() }
            .filter { it.isNotBlank() }
            .map { line ->
                val parts = line.split(",", limit = 2).map { it.trim() }
                // The text field has no room for a linked sending account
                // (desktop sets it), so an alias kept here keeps its link.
                val sendVia =
                    account.aliases
                        .firstOrNull { it.email.equals(parts[0], ignoreCase = true) }
                        ?.sendVia
                        .orEmpty()
                AccountAliasParams(email = parts[0], name = parts.getOrElse(1) { "" }, sendVia = sendVia)
            }.filter { it.email.isNotBlank() }
            .toList()
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                client.setAccountName(AccountNameParams(account.id, displayName.trim()))
                // A server keeps no pictures, and which accounts are paused itself.
                if (core.offers(MobileCommand.AccountSetAvatar)) {
                    client.setAccountAvatar(AccountAvatarParams(account.id, avatarUrl.trim()))
                }
                if (core.offers(MobileCommand.AccountSetChatWallpaper)) {
                    client.setAccountChatWallpaper(AccountChatWallpaperParams(account.id, presetId = wallpaperPresetId.trim()))
                }
                if (!accountSummaryIsRss(account)) {
                    client.setAccountSenderName(AccountNameParams(account.id, senderName.trim()))
                    client.setAccountAliases(AccountAliasesParams(account.id, aliases))
                }
                client.setAccountImages(AccountFlagParams(account.id, loadRemoteImages))
                client.setAccountConversationHtml(AccountFlagParams(account.id, conversationHtml))
                client.setAccountUnified(AccountFlagParams(account.id, includedInUnified))
                client.setAccountMuted(AccountFlagParams(account.id, muted))
                if (core.offers(MobileCommand.AccountSetPaused)) {
                    client.setAccountPaused(AccountFlagParams(account.id, paused))
                }
                if (accountSummaryIsRss(account)) {
                    client.setAccountRssSyncInterval(AccountRssSyncIntervalParams(account.id, rssSyncIntervalMinutes.coerceIn(5, 1440)))
                }
                client.listAccounts()
            }
        }.onSuccess {
            applyAccounts(it)
            // Watch what is no longer paused, and nothing that now is.
            if (paused != account.paused) mobileHost.syncLiveMailPush(liveMailPushEnabled)
            accountSettingsTargetId = null
            status = trs("mobile.status.accountSettingsSaved")
        }.onFailure {
            status = trsError("mobile.status.accountSettingsFailed", it)
        }
    }
}

/** Give an account, of mail, feeds or chats, a row in the drawer or none. */
internal fun MeronMobileState.setNavigationVisible(
    accountId: String,
    visible: Boolean,
) {
    hiddenNavigationAccountIds =
        if (visible) {
            hiddenNavigationAccountIds - accountId
        } else {
            hiddenNavigationAccountIds + accountId
        }
    saveAppStringSet(prefs, HIDDEN_NAV_ACCOUNTS_PREF, hiddenNavigationAccountIds)
}

internal fun MeronMobileState.setAccountNavigationVisible(
    account: AccountSummary,
    visible: Boolean,
) {
    setNavigationVisible(account.id, visible)
    if (!visible && selectedCoreAccountId == account.id) {
        selectedCoreAccountId = UNIFIED_ACCOUNT_ID
        selectedCoreFolder = INBOX_FOLDER
        selectedCoreThread = null
        messages = emptyList()
        coreThreads = emptyList()
        mailboxCursor = ""
        mailboxAccountCursors = emptyMap()
    }
}

internal fun MeronMobileState.removeAccount(
    account: AccountSummary,
    onlyThisDevice: Boolean = false,
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    scope.launch {
        runCatching {
            val directory = deviceSync.directory.map { it.naturalId }.distinct()
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                client.removeAccount(AccountIdParams(account.id), onlyThisDevice, directory)
                client.listAccounts()
            }
        }.onSuccess {
            hiddenNavigationAccountIds = hiddenNavigationAccountIds - account.id
            saveAppStringSet(prefs, HIDDEN_NAV_ACCOUNTS_PREF, hiddenNavigationAccountIds)
            selectedCoreThread = null
            messages = emptyList()
            coreThreads = emptyList()
            applyAccounts(it)
            clearMailFolderForAccount(prefs, account.id)
            reloadCustomViews()
            if (onlyThisDevice) readOrKeep(Unit) { deviceSync.refreshChoices() }
            status = trs("mobile.status.accountRemoved")
            syncCoreThreads(syncFirst = false, successStatus = trs("mobile.status.accountRemoved"))
        }.onFailure {
            status = trsError("mobile.status.removeAccountFailed", it)
        }
    }
}

internal fun MeronMobileState.moveAccount(
    account: AccountSummary,
    delta: Int,
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    val oldIndex = coreAccounts.indexOfFirst { it.id == account.id }
    val newIndex = (oldIndex + delta).coerceIn(0, coreAccounts.lastIndex)
    if (oldIndex < 0 || oldIndex == newIndex) return
    val next = coreAccounts.toMutableList()
    val moved = next.removeAt(oldIndex)
    next.add(newIndex, moved)
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                client.reorderAccounts(AccountReorderParams(next.map { it.id }))
                client.listAccounts()
            }
        }.onSuccess {
            applyAccounts(it, preferEmail = account.email.ifBlank { account.id })
            status = trs("mobile.status.accountMoved")
        }.onFailure {
            status = trsError("mobile.status.moveAccountFailed", it)
        }
    }
}
