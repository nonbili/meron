package jp.nonbili.meron.ui

import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.runtime.Composable
import androidx.compose.ui.ExperimentalComposeUiApi
import jp.nonbili.meron.shared.accountSummaryIsRss
import kotlin.io.encoding.ExperimentalEncodingApi

@OptIn(ExperimentalMaterial3Api::class, ExperimentalEncodingApi::class, ExperimentalComposeUiApi::class)
@Composable
internal fun MeronAppDialogs(
    state: MeronMobileState,
    appVersion: String,
    activeKanbanBoard: KanbanBoardSpec?,
) {
    with(state) {
        if (showScheduledMail) ScheduledMailScreen(state)

        if (showAddFeedDialog) {
            AddFeedDialog(
                url = addFeedUrl,
                onUrlChange = {
                    addFeedUrl = it
                    addFeedError = ""
                },
                error = addFeedError,
                submitting = addFeedSubmitting,
                onAdd = ::addFeedToSelectedRssAccount,
                accountRetention = coreAccounts.firstOrNull { it.id == selectedCoreAccountId }?.rssRetentionLimit ?: 0,
                onDismiss = {
                    if (!addFeedSubmitting) {
                        showAddFeedDialog = false
                        addFeedError = ""
                    }
                },
            )
        }

        selectedTagThread?.let { thread ->
            TagDialog(thread = thread, onDismiss = { selectedTagThread = null })
        }

        if (showTagsDialog) {
            TagsDialog(onDismiss = { showTagsDialog = false })
        }

        selectedMailMoveThreads.takeIf { it.isNotEmpty() }?.let { threads ->
            MoveThreadDialog(
                threads = threads,
                accounts = coreAccounts.filterNot { accountSummaryIsRss(it) },
                folders =
                    coreAccounts
                        .filterNot { accountSummaryIsRss(it) }
                        .flatMap { account -> foldersByAccount[account.id].orEmpty() },
                recentTransfers = recentTransferItems(threads),
                onMove = { folder ->
                    selectedMailMoveThreads = emptyList()
                    moveThreadsToFolder(threads, folder.name, folder.accountId.ifBlank { null }) {
                        // A swiped row was never selected; other rows may be by now.
                        selectedMailThreadIds = selectedMailThreadIds - threads.map { it.id }.toSet()
                    }
                },
                onNewFolder = { accountId ->
                    selectedMailMoveThreads = emptyList()
                    promptTransferFolder(accountId) { folder ->
                        moveThreadsToFolder(threads, folder.name, accountId) {
                            selectedMailThreadIds = selectedMailThreadIds - threads.map { it.id }.toSet()
                        }
                    }
                },
                onDismiss = { selectedMailMoveThreads = emptyList() },
            )
        }

        selectedMailCopyThreads.takeIf { it.isNotEmpty() }?.let { threads ->
            CopyThreadDialog(
                threads = threads,
                accounts = coreAccounts.filterNot { accountSummaryIsRss(it) },
                folders =
                    coreAccounts
                        .filterNot { accountSummaryIsRss(it) }
                        .flatMap { account -> foldersByAccount[account.id].orEmpty() },
                recentTransfers = recentTransferItems(threads),
                onCopy = { folder ->
                    selectedMailCopyThreads = emptyList()
                    copyThreadsToFolder(threads, folder)
                    selectedMailThreadIds = emptySet()
                },
                onNewFolder = { accountId ->
                    selectedMailCopyThreads = emptyList()
                    promptTransferFolder(accountId) { folder ->
                        copyThreadsToFolder(threads, folder)
                        selectedMailThreadIds = emptySet()
                    }
                },
                onDismiss = { selectedMailCopyThreads = emptyList() },
            )
        }

        pendingEmptyFolder?.let { target ->
            EmptyFolderDialog(
                folderName = target.folderName,
                onConfirm = {
                    pendingEmptyFolder = null
                    emptyMailFolder(
                        accountId = target.accountId,
                        folderId = target.folderId,
                        column = target.column,
                    )
                },
                onDismiss = { pendingEmptyFolder = null },
            )
        }

        pendingDeleteFolder?.let { target ->
            DeleteFolderDialog(
                folderName = target.folderName,
                nested = target.nested,
                feeds = target.accountId.startsWith("rss-"),
                onConfirm = {
                    pendingDeleteFolder = null
                    deleteMailFolder(
                        accountId = target.accountId,
                        folderId = target.folderId,
                        column = target.column,
                    )
                },
                onDismiss = { pendingDeleteFolder = null },
            )
        }

        certPrompt?.let { prompt ->
            CertificateTrustDialog(
                server = "${prompt.host}:${prompt.port}",
                certificate = prompt.certificate,
                busy = certPromptBusy,
                onTrust = ::trustPromptedCertificate,
                onDismiss = ::dismissCertificatePrompt,
            )
        }

        if (showAboutDialog) {
            AboutDialog(
                appVersion = appVersion,
                onOpenUrl = services::openUrl,
                onShowChangelog = {
                    showAboutDialog = false
                    showChangelogDialog = true
                    loadChangelog()
                },
                onDismiss = { showAboutDialog = false },
            )
        }

        if (pendingCrashReport.isNotBlank()) {
            CrashReportDialog(
                summary = pendingCrashReport,
                onSend = {
                    pendingCrashReport = ""
                    mobileHost.clearPendingCrashReport()
                    mobileHost.shareDiagnosticLog()
                },
                onDismiss = {
                    pendingCrashReport = ""
                    mobileHost.clearPendingCrashReport()
                },
            )
        }

        if (showChangelogDialog) {
            ChangelogDialog(
                releases = changelog,
                loading = changelogLoading,
                error = changelogError,
                onDismiss = { showChangelogDialog = false },
            )
        }

        messageSourceView?.let { view ->
            MessageSourceDialog(
                view = view,
                onDismiss = { messageSourceView = null },
                onRetry = ::loadMessageSource,
                onCopy = ::copyMessageSource,
                onSave = ::saveMessageSource,
            )
        }

        imagePreview?.let { preview ->
            ImagePreviewDialog(
                preview = preview,
                onShare = { shareImagePreview(preview) },
                onCopy = { copyImagePreview(preview) },
                onDismiss = { imagePreview = null },
            )
        }

        if (showKanbanColumnDialog && screen == Screen.Kanban) {
            ListUnarchivedChats(chats)
            KanbanColumnDialog(
                accounts = coreAccounts,
                board = activeKanbanBoard,
                foldersByAccount = foldersByAccount,
                chats = chats,
                onApply = {
                    applyKanbanColumns(it)
                    showKanbanColumnDialog = false
                },
                onCreateFolder = { promptNewFolder(it, NewFolderPlacement.AddColumn(activeKanbanBoardId)) },
                onDismiss = { showKanbanColumnDialog = false },
            )
        }

        FolderNameDialogs(state)
        CustomViewDialogs(state)
        StartupTargetDialog(state)
    }
}

@Composable
private fun FolderNameDialogs(state: MeronMobileState) {
    with(state) {
        pendingNewFolder?.let { target ->
            FolderNameDialog(
                title = tr("folders.newFolderOrLabel"),
                confirmLabel = tr("folders.create"),
                name = folderNameInput,
                hint =
                    tr(
                        "folders.subfolderHint",
                        mapOf("delimiter" to folderTreeDelimiter(foldersByAccount[target.account.id].orEmpty())),
                    ),
                onNameChange = {
                    folderNameInput = it
                    newFolderError = ""
                },
                error = newFolderError,
                busy = creatingNewFolder === target,
                onConfirm = { createMailFolder(target, folderNameInput) },
                onDismiss = { pendingNewFolder = null },
            )
        }

        pendingRenameFolder?.let { target ->
            FolderNameDialog(
                title = tr("folders.rename.title", mapOf("folder" to target.folderName)),
                confirmLabel = tr("folders.rename.confirmButton"),
                name = folderNameInput,
                onNameChange = { folderNameInput = it },
                onConfirm = { renameMailFolder(target, folderNameInput) },
                onDismiss = { pendingRenameFolder = null },
            )
        }
    }
}
