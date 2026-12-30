package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.PersonAdd
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.outlined.Drafts
import androidx.compose.material.icons.outlined.NotificationsNone
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.untrustedCertificateProtocol
import kotlinx.coroutines.delay

/** The banner over the list: an account to reconnect, a failed sync or action, or notifications to allow. */
@Composable
internal fun MeronMobileState.MailStatusBanners(selectedAccount: AccountSummary?) {
    val reconnectAccount2 = selectedAccount?.takeIf { it.needsReconnect }
    when {
        reconnectAccount2 != null -> {
            StatusBanner(
                message =
                    tr(
                        "mobile.status.cantSignIn",
                        mapOf("account" to reconnectAccount2.email.ifBlank { reconnectAccount2.displayName }),
                    ),
                isError = true,
                actionLabel = tr("settings.account.reconnectButton"),
                onAction = { reconnectAccount(reconnectAccount2) },
                onDismiss = null,
            )
        }

        syncError != null -> {
            SyncErrorBanner(syncError!!)
        }

        errorBanner != null -> {
            ErrorBanner(errorBanner!!, selectedAccount)
        }

        !notificationPermissionGranted &&
            !notificationBannerDismissed &&
            coreAccounts.isNotEmpty() &&
            initialThreadsLoaded &&
            !syncing -> {
            StatusBanner(
                message = tr("mobile.mail.notificationsBannerText"),
                isError = false,
                icon = Icons.Outlined.NotificationsNone,
                actionLabel = tr("mobile.mail.notificationsBannerEnable"),
                onAction = {
                    mobileHost.requestNotificationPermission()
                    notificationPermissionGranted = mobileHost.notificationsEnabled()
                },
                onDismiss = {
                    notificationBannerDismissed = true
                    saveAppBoolean(prefs, NOTIFICATION_BANNER_DISMISSED_PREF, true)
                },
            )
        }
    }
}

/** A sync that failed, with what would fix it. */
@Composable
private fun MeronMobileState.SyncErrorBanner(failure: MobileSyncError) {
    val failedAccount = failure.accountId?.let { id -> coreAccounts.firstOrNull { it.id == id } }
    val accountLabel = mobileConnectivityAccountLabel(failure.accountId, coreAccounts)
    val proxyEndpoint = mobileProxyEndpointFromSyncError(failure.message)
    val authLike = isAuthError(failure.message)
    // A certificate we cannot validate is not a retryable
    // failure: nothing changes until the user looks at the
    // certificate and decides to trust it.
    val untrustedCert =
        failedAccount != null && untrustedCertificateProtocol(failure.message) != null
    StatusBanner(
        message =
            when {
                untrustedCert -> {
                    tr("accounts.certificate.title")
                }

                proxyEndpoint != null && accountLabel != null -> {
                    tr(
                        "connectivity.proxyFailedAccount",
                        mapOf("proxy" to proxyEndpoint, "account" to accountLabel),
                    )
                }

                accountLabel != null -> {
                    tr("connectivity.syncFailedAccount", mapOf("account" to accountLabel))
                }

                else -> {
                    tr("connectivity.syncFailed")
                }
            },
        isError = true,
        actionLabel =
            when {
                untrustedCert -> tr("accounts.certificate.show")
                proxyEndpoint != null -> tr("settings.network.proxy")
                authLike && failedAccount != null -> tr("settings.account.reconnectButton")
                else -> tr("connectivity.retry")
            },
        onAction = {
            when {
                untrustedCert -> {
                    showServerCertificate(failedAccount!!.id, failure.message)
                }

                proxyEndpoint != null -> {
                    previousTopScreen = Screen.Mail
                    val customAccountProxy =
                        failedAccount?.proxy?.mode == "http" ||
                            failedAccount?.proxy?.mode == "socks5"
                    accountSettingsTargetId = failedAccount?.id?.takeIf { customAccountProxy }
                    accountSettingsProxyTargetId = accountSettingsTargetId
                    settingsGeneralTarget = !customAccountProxy
                    screen = Screen.Settings
                }

                authLike && failedAccount != null -> {
                    reconnectAccount(failedAccount)
                }

                else -> {
                    syncCoreThreads()
                }
            }
        },
        onDismiss = { syncError = null },
    )
}

/** An action that failed, with what would fix it. */
@Composable
private fun MeronMobileState.ErrorBanner(
    message: String,
    selectedAccount: AccountSummary?,
) {
    val authLike = isAuthError(message)
    val certificateAccountId = certificateErrorAccountId(selectedAccount?.id, pendingCertificateRetry)
    val certificateAccount = coreAccounts.firstOrNull { it.id == certificateAccountId }
    // Send failures land here too, so this is where an
    // untrusted submission-server certificate shows up.
    val untrustedCert =
        certificateAccount != null && untrustedCertificateProtocol(message) != null
    StatusBanner(
        message = if (untrustedCert) tr("accounts.certificate.title") else plainReasonKey(message)?.let { tr(it) } ?: message,
        details = message.takeIf { !untrustedCert && plainReasonKey(message) != null },
        isError = true,
        actionLabel =
            when {
                untrustedCert -> tr("accounts.certificate.show")
                authLike && selectedAccount != null -> tr("settings.account.reconnectButton")
                else -> tr("connectivity.retry")
            },
        onAction = {
            when {
                untrustedCert -> {
                    showServerCertificate(
                        certificateAccount.id,
                        message,
                        pendingCertificateRetry,
                    )
                }

                authLike && selectedAccount != null -> {
                    reconnectAccount(selectedAccount)
                }

                else -> {
                    syncCoreThreads()
                }
            }
        },
        onDismiss = { errorBanner = null },
    )
}

/** Logs a mail list stuck on its loader, and gives up on the load in the end. */
@Composable
internal fun MeronMobileState.MailLoadWatchdog(showingBlockingInboxLoad: Boolean) {
    LaunchedEffect(
        screen,
        initialAccountsLoaded,
        accountsLoading,
        coreAccounts.size,
        coreThreads.size,
        syncing,
        initialThreadsLoaded,
        selectedCoreAccountId,
        selectedCoreFolder,
    ) {
        if (screen == Screen.Mail) {
            Log.i(
                "MailLoad",
                "render mail blocking=$showingBlockingInboxLoad initialAccountsLoaded=$initialAccountsLoaded accountsLoading=$accountsLoading accounts=${coreAccounts.size} threads=${coreThreads.size} syncing=$syncing initialThreadsLoaded=$initialThreadsLoaded selectedAccount=$selectedCoreAccountId folder=$selectedCoreFolder",
            )
        }
    }
    LaunchedEffect(
        screen,
        showingBlockingInboxLoad,
        activeMailboxLoadKey,
        activeMailboxLoadStartedAtMillis,
    ) {
        if (screen != Screen.Mail || !showingBlockingInboxLoad) return@LaunchedEffect
        delay(MAILBOX_BLOCKING_WARN_AFTER_MS)
        val stillBlocking =
            screen == Screen.Mail &&
                (
                    !initialAccountsLoaded ||
                        accountsLoading ||
                        (coreThreads.isEmpty() && (syncing || !initialThreadsLoaded))
                )
        if (stillBlocking && !blockingMailboxLoadWarned) {
            blockingMailboxLoadWarned = true
            Log.w(
                "MailLoad",
                "mail UI still blocking after ${MAILBOX_BLOCKING_WARN_AFTER_MS}ms accountsLoaded=$initialAccountsLoaded accountsLoading=$accountsLoading accounts=${coreAccounts.size} threads=${coreThreads.size} syncing=$syncing initialThreadsLoaded=$initialThreadsLoaded activeLoad=$activeMailboxLoadKey selectedAccount=$selectedCoreAccountId folder=$selectedCoreFolder",
            )
        }
        delay(MAILBOX_BLOCKING_TIMEOUT_MS - MAILBOX_BLOCKING_WARN_AFTER_MS)
        val stillBlocked = {
            screen == Screen.Mail &&
                coreAccounts.isNotEmpty() &&
                coreThreads.isEmpty() &&
                (syncing || !initialThreadsLoaded)
        }
        if (stillBlocked() && syncing) {
            // The sync request is still in flight — a slow
            // first sync, not a failure. Switch the loader
            // copy and give it until the hard cap before
            // treating it as an error.
            Log.w(
                "MailLoad",
                "mail sync still running after ${MAILBOX_BLOCKING_TIMEOUT_MS}ms accounts=${coreAccounts.size} activeLoad=$activeMailboxLoadKey selectedAccount=$selectedCoreAccountId folder=$selectedCoreFolder",
            )
            blockingMailboxLoadSlow = true
            delay(MAILBOX_BLOCKING_HARD_TIMEOUT_MS - MAILBOX_BLOCKING_TIMEOUT_MS)
        }
        if (stillBlocked()) expireBlockingMailboxLoad()
    }
}

/** The mail list, or what shows while there is none: loading, no accounts, or an empty folder. */
@Composable
internal fun MeronMobileState.MailRouteList(
    selectedAccountIsRss: Boolean,
    mailSelectionActive: Boolean,
    mailListPosition: MailListPosition,
    showingBlockingInboxLoad: Boolean,
) {
    val view = customViewFor(selectedCoreAccountId)
    var chatDialog by remember { mutableStateOf<ChatDialog?>(null) }
    ListedChatDialogs(this, chatDialog) { chatDialog = it }
    if (view != null && view.folders.any { isChatSource(it.accountId) }) ListUnarchivedChats(chats)
    val words = mailSearch.trim()
    val listsPeople = view?.listsPeople == true
    val filter = if (listsPeople) peopleFilter(mailFilter) else mailFilter
    // Nothing was fetched yet, or the fetch failed, which shows as for any other mailbox.
    val awaitsMail =
        coreThreads.isEmpty() &&
            (syncing || !initialThreadsLoaded || initialMailboxSyncFailed == mailboxSyncKey(selectedCoreAccountId, selectedCoreFolder))
    val listedChats =
        chats
            .listedIn(view)
            .filter { chatPassesFilter(it, filter, mailAttachmentsOnly && !listsPeople) && chats.titleOf(it).contains(words, ignoreCase = true) }
    PullToRefreshBox(
        isRefreshing = syncing && !showingBlockingInboxLoad,
        onRefresh = { syncCoreThreads(scrollToTopOnSuccess = true) },
        modifier = Modifier.fillMaxSize(),
    ) {
        when {
            !initialAccountsLoaded || accountsLoading -> {
                LoadingState(
                    tr(if (coreMigrating) "connectivity.upgradingStore" else "mobile.status.loadingInbox"),
                )
            }

            coreAccounts.isEmpty() -> {
                EmptyState(
                    icon = Icons.Filled.PersonAdd,
                    title = tr("empty.welcomeTitle"),
                    text = tr("empty.mailOrRssSetupText"),
                    actionLabel = tr("accounts.actions.addAccount"),
                    onAction = {
                        resetPasswordAccountForm()
                        showAddAccount(AddAccountSection.Mail)
                    },
                )
            }

            listsPeople && (listedPeople().isNotEmpty() || listedChats.isNotEmpty() || !awaitsMail) -> {
                PeopleList(
                    chats = listedChats,
                    chatRow = { chat ->
                        ChatRow(chats, chat, chats.titleOf(chat), showsAccount = true, onDialog = { chatDialog = it }) { openChatFromHere(chat.ref) }
                    },
                    position = mailListPosition,
                )
            }

            coreThreads.isEmpty() && listedChats.isEmpty() && (syncing || !initialThreadsLoaded) -> {
                LoadingState(
                    if (selectedAccountIsRss) {
                        if (blockingMailboxLoadSlow) {
                            tr("mobile.status.stillSyncingFeeds")
                        } else {
                            tr("mobile.status.loadingFeeds")
                        }
                    } else if (syncingUnfetchedMailbox) {
                        tr("threads.actions.syncing")
                    } else if (blockingMailboxLoadSlow) {
                        tr("mobile.status.stillSyncingInbox")
                    } else {
                        tr("mobile.status.loadingInbox")
                    },
                )
            }

            coreThreads.isEmpty() && listedChats.isEmpty() -> {
                EmptyMailbox(selectedAccountIsRss)
            }

            else -> {
                MailList(
                    threads = coreThreads,
                    chats = listedChats,
                    chatRow = { chat ->
                        ChatRow(chats, chat, chats.titleOf(chat), showsAccount = true, onDialog = { chatDialog = it }) {
                            // A tap while mail is being selected is meant for the selection.
                            if (!mailSelectionActive) openChatFromHere(chat.ref)
                        }
                    },
                    accounts = coreAccounts,
                    position = mailListPosition,
                    scrollToTopRequest = mailListScrollToTopRequest,
                    canLoadMore = pageableCoreAccounts().isNotEmpty(),
                    loadingMore = loadingMoreThreads,
                    onOpen = { readCoreThread(it, browseSource = ThreadBrowseSource.MailList) },
                    onToggleStar = ::toggleStar,
                    onArchive = { thread ->
                        swipeMoveRequest++
                        archiveOrRemove(thread)
                    },
                    onMove = ::askWhereToMoveSwipedThread,
                    onDelete = { thread ->
                        swipeMoveRequest++
                        deleteThread(thread)
                    },
                    swipeStartToEndAction = swipeStartToEndAction,
                    swipeEndToStartAction = swipeEndToStartAction,
                    selectedThreadIds = selectedMailThreadIds,
                    selectionActive = mailSelectionActive,
                    onToggleSelected = { thread ->
                        selectedMailThreadIds =
                            if (thread.id in selectedMailThreadIds) {
                                selectedMailThreadIds - thread.id
                            } else {
                                selectedMailThreadIds + thread.id
                            }
                        if (selectedMailThreadIds.isEmpty()) {
                            mailSelectionMenuOpen = false
                        }
                    },
                    onLongPress = { thread ->
                        selectedMailThreadIds =
                            if (thread.id in selectedMailThreadIds) {
                                selectedMailThreadIds
                            } else {
                                selectedMailThreadIds + thread.id
                            }
                    },
                    onLoadMore = { userInitiated ->
                        loadMoreCoreThreads(quiet = !userInitiated)
                    },
                    showSenderImages = showSenderImages,
                    showAccountBadge = isMergedAccount(selectedCoreAccountId),
                    viewedAccountId = selectedCoreAccountId,
                    viewedFolderId = selectedCoreFolder,
                    folders = coreFolders,
                    foldersByAccount = foldersByAccount,
                )
            }
        }
    }
}

@Composable
private fun MeronMobileState.EmptyMailbox(isRss: Boolean) {
    if (initialMailboxSyncFailed == mailboxSyncKey(selectedCoreAccountId, selectedCoreFolder)) {
        EmptyState(
            icon = Icons.Outlined.Drafts,
            title = tr("mail.toast.syncFailed"),
            text = "",
            actionLabel = tr("connectivity.retry"),
            onAction = { syncCoreThreads(syncFirst = false, syncUnfetched = true) },
        )
        return
    }

    val narrowed = mailSearch.isNotBlank() || mailFilter != FilterMode.All || mailAttachmentsOnly
    // A narrowed page can be empty with older mail still to read.
    val canPageOn = narrowed && pageableCoreAccounts().isNotEmpty()
    EmptyState(
        icon = Icons.Outlined.Drafts,
        title =
            when {
                narrowed -> tr("empty.noMatchingMail")
                isRss -> tr("empty.noFeeds")
                else -> tr("empty.nothingHereYet")
            },
        text =
            when {
                narrowed -> tr("empty.adjustSearchFilter")
                isRss -> tr("empty.addFeedToStart")
                else -> ""
            },
        actionLabel =
            when {
                canPageOn -> tr("threads.actions.loadMore")
                isRss -> null
                else -> tr("mobile.mail.syncMailbox")
            },
        onAction =
            when {
                canPageOn -> ({ loadMoreCoreThreads(quiet = false) })
                isRss -> null
                else -> ({ syncCoreThreads() })
            },
    )
}
