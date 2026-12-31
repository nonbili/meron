package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.backhandler.BackHandler
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.ProxySpec
import jp.nonbili.meron.shared.QuietRange
import jp.nonbili.meron.shared.SignatureSpec
import jp.nonbili.meron.shared.StorageUsage
import jp.nonbili.meron.shared.protocol.ChatSetAccountParams
import jp.nonbili.meron.shared.protocol.ChatWallpaper
import jp.nonbili.meron.shared.protocol.ComposeDefaults
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

@OptIn(ExperimentalMaterial3Api::class, ExperimentalComposeUiApi::class)
@Composable
internal fun SettingsScreen(
    rulesPage: @Composable (Modifier, (RuleEditorBar?) -> Unit) -> Unit,
    /** Settings › Calendars & tasks (CalendarsTasksPage), given its modifier. */
    calendarsPage: @Composable (Modifier) -> Unit,
    deviceSync: DeviceSyncState,
    syncPage: @Composable (Modifier) -> Unit,
    onFinishSyncSetup: (AccountSummary) -> Unit,
    encryptionRevision: Int,
    onOpenTags: () -> Unit,
    onBack: () -> Unit,
    initialGeneral: Boolean,
    onConsumeInitialGeneral: () -> Unit,
    initialAccountId: String?,
    initialAccountProxy: Boolean,
    onConsumeInitialAccount: () -> Unit,
    snackbarHost: @Composable () -> Unit,
    chats: ChatsState,
    onChatDialog: (ChatDialog) -> Unit,
    onChatSignIn: (service: String) -> Unit,
    onChatNavigationChange: (accountId: String, visible: Boolean) -> Unit,
    onPickChatWallpaper: (accountId: String) -> Unit,
    /** Whether to show the chat accounts first. */
    initialChatAccounts: Boolean,
    onConsumeInitialChatAccounts: () -> Unit,
    initialKanbanBoardId: String?,
    onConsumeInitialKanbanBoard: () -> Unit,
    accounts: List<AccountSummary>,
    hiddenNavigationAccountIds: Set<String>,
    kanbanBoards: List<KanbanBoardSpec>,
    onSaveKanbanBoard: (
        board: KanbanBoardSpec,
        name: String,
        avatarUrl: String,
        wallpaperPresetId: String,
        wallpaperUrl: String,
    ) -> Unit,
    onDeleteKanbanBoard: (KanbanBoardSpec) -> Unit,
    onCreateKanbanBoard: () -> String,
    onAddMailAccount: () -> Unit,
    onAddFeedAccount: () -> Unit,
    onSaveAccountSettings: (
        account: AccountSummary,
        displayName: String,
        senderName: String,
        avatarUrl: String,
        wallpaperPresetId: String,
        loadRemoteImages: Boolean,
        conversationHtml: Boolean,
        includedInUnified: Boolean,
        showInNavigation: Boolean,
        muted: Boolean,
        paused: Boolean,
        rssSyncIntervalMinutes: Int,
        aliasesText: String,
    ) -> Unit,
    onPickAccountAvatar: (AccountSummary) -> Unit,
    onPickAccountWallpaper: (AccountSummary) -> Unit,
    onPickKanbanBoardAvatar: (KanbanBoardSpec) -> Unit,
    onPickKanbanBoardWallpaper: (KanbanBoardSpec) -> Unit,
    onMoveAccountUp: (AccountSummary) -> Unit,
    onMoveAccountDown: (AccountSummary) -> Unit,
    onRemoveAccount: (AccountSummary, Boolean) -> Unit,
    themeChoice: ThemeChoice,
    systemDark: Boolean,
    onThemeChoiceChange: (ThemeChoice) -> Unit,
    customThemes: List<CustomTheme>,
    onImportCustomTheme: (CustomTheme) -> Unit,
    onDeleteCustomTheme: (CustomTheme) -> Unit,
    onShareCustomTheme: (CustomTheme) -> Unit,
    appLanguageTag: String,
    onAppLanguageChange: (String) -> Unit,
    showSenderImages: Boolean,
    onToggleSenderImages: () -> Unit,
    showThreadAvatars: Boolean,
    onToggleThreadAvatars: () -> Unit,
    threadPreviewLine: Boolean,
    onToggleThreadPreviewLine: () -> Unit,
    darkMailBodies: Boolean,
    onToggleDarkMailBodies: () -> Unit,
    longMessages: LongMessages,
    onLongMessagesChange: (LongMessages) -> Unit,
    pullToClose: Boolean,
    onTogglePullToClose: () -> Unit,
    autoFitMessages: Boolean,
    onToggleAutoFitMessages: () -> Unit,
    scrollLongHtmlMessages: Boolean,
    onToggleScrollLongHtmlMessages: () -> Unit,
    conversationFooter: ConversationFooter,
    onConversationFooterChange: (ConversationFooter) -> Unit,
    swipeStartToEndAction: SwipeAction,
    onSwipeStartToEndActionChange: (SwipeAction) -> Unit,
    swipeEndToStartAction: SwipeAction,
    onSwipeEndToStartActionChange: (SwipeAction) -> Unit,
    swipeMessageToReply: Boolean,
    onToggleSwipeMessageToReply: () -> Unit,
    conversationToolbar: List<ConversationToolbarAction>,
    onConversationToolbarChange: (List<ConversationToolbarAction>) -> Unit,
    showUnreadBadges: Boolean,
    onToggleUnreadBadges: () -> Unit,
    startScreenLabel: String,
    onOpenStartScreen: () -> Unit,
    showUnifiedInboxNav: Boolean,
    onToggleUnifiedInboxNav: () -> Unit,
    sendShortcutMode: SendShortcutMode,
    onToggleSendShortcut: () -> Unit,
    quoteReplies: Boolean,
    onToggleQuoteReplies: () -> Unit,
    suggestContactsFrom: String,
    onSuggestContactsFromChange: (String) -> Unit,
    // Null where the host has no contacts to offer.
    suggestDeviceContacts: Boolean?,
    deviceContactsRefused: Boolean,
    onSuggestDeviceContactsChange: (Boolean) -> Unit,
    markAsReadAfter: Int,
    onMarkAsReadAfterChange: (Int) -> Unit,
    mailTranslationEngine: MailTranslationEngine?,
    onMailTranslationEngineChange: (MailTranslationEngine) -> Unit,
    conversationLayout: ConversationLayout,
    onToggleConversationLayout: () -> Unit,
    appFontScale: Int,
    onAppFontScaleChange: (Int) -> Unit,
    messageFontScale: Int,
    onMessageFontScaleChange: (Int) -> Unit,
    appProxy: ProxySpec,
    onSaveAppProxy: (ProxySpec) -> Unit,
    appSignatureHtml: String,
    onSaveAppSignature: (String) -> Unit,
    remoteImageSenders: List<String>,
    detectOneTimeCodes: Boolean,
    onToggleDetectOneTimeCodes: () -> Unit,
    onAddRemoteImageSender: (String) -> Unit,
    onRemoveRemoteImageSender: (String) -> Unit,
    onSaveAccountSignature: (AccountSummary, SignatureSpec) -> Unit,
    onSaveAccountColor: (AccountSummary, String) -> Unit,
    /** Writable synced calendars an account's invitations can go in; empty
     *  while the calendar is off. */
    inviteCalendars: List<SyncedCalendar>,
    appInviteCalendar: String,
    localCalendarOn: Boolean,
    onSaveAccountInviteCalendar: (AccountSummary, String?) -> Unit,
    onSaveAccountComposeDefaults: (AccountSummary, ComposeDefaults) -> Unit,
    onSaveAccountRssRetention: (AccountSummary, Long) -> Unit = { _, _ -> },
    onSaveAccountProxy: (AccountSummary, ProxySpec) -> Unit,
    onSaveAccountServerSettings: (AccountSummary, ServerSettingsDraft) -> Unit,
    foldersByAccount: Map<String, List<FolderSummary>>,
    onRequestAccountFolders: (AccountSummary) -> Unit,
    onSetFolderNotify: (FolderSummary, Boolean) -> Unit,
    kanbanColumnWidth: Int,
    onCycleKanbanColumnWidth: () -> Unit,
    notificationsNeedPermission: Boolean,
    onEnableNotifications: () -> Unit,
    supportsBackgroundPush: Boolean,
    liveMailPushEnabled: Boolean,
    onToggleLiveMailPush: () -> Unit,
    notificationActions: Set<String>,
    onToggleNotificationAction: (String) -> Unit,
    quietHours: List<QuietRange>?,
    onSaveQuietHours: (List<QuietRange>) -> Unit,
    backgroundSyncEnabled: Boolean,
    onToggleBackgroundSync: () -> Unit,
    onRefreshBackground: () -> Unit,
    readDiagnosticLog: () -> String,
    onShareDiagnosticLog: () -> Unit,
    pollIntervalMinutes: Int,
    onCyclePollInterval: () -> Unit,
    storageUsage: StorageUsage?,
    storageBusy: Boolean,
    storageClearConfirming: Boolean,
    onRefreshStorage: () -> Unit,
    onClearStorageCache: () -> Unit,
    onExportBackup: () -> Unit,
    onRestoreBackup: () -> Unit,
    backupBusy: Boolean,
) {
    var showLanguagePicker by remember { mutableStateOf(false) }
    var showAppTextSize by remember { mutableStateOf(false) }
    var showMessageTextSize by remember { mutableStateOf(false) }
    val settingsNavController = rememberNavController()
    val settingsBackStackEntry by settingsNavController.currentBackStackEntryAsState()
    var selectedSettingsAccountId by remember { mutableStateOf<String?>(null) }
    var selectedSettingsBoardId by remember { mutableStateOf<String?>(null) }
    // Kept while signing in to it again.
    var selectedChatAccountId by rememberSaveable { mutableStateOf<String?>(null) }
    var focusAccountProxy by remember { mutableStateOf(false) }
    var directOpenRoute by remember { mutableStateOf<String?>(null) }
    // An open rule takes over the Rules page, and back closes it first.
    var ruleEditor by remember { mutableStateOf<RuleEditorBar?>(null) }
    val page =
        when (settingsBackStackEntry?.destination?.route ?: SettingsRoutes.Root) {
            SettingsRoutes.General -> SettingsPage.General
            SettingsRoutes.Messages -> SettingsPage.Messages
            SettingsRoutes.Composer -> SettingsPage.Composer
            SettingsRoutes.Rules -> SettingsPage.Rules
            SettingsRoutes.Account -> selectedSettingsAccountId?.let { SettingsPage.AccountDetail(it) } ?: SettingsPage.Root
            SettingsRoutes.AccountWallpaper -> selectedSettingsAccountId?.let { SettingsPage.AccountWallpaper(it) } ?: SettingsPage.Root
            SettingsRoutes.KanbanBoard -> selectedSettingsBoardId?.let { SettingsPage.KanbanBoardDetail(it) } ?: SettingsPage.Root
            SettingsRoutes.KanbanBoardWallpaper -> selectedSettingsBoardId?.let { SettingsPage.KanbanBoardWallpaper(it) } ?: SettingsPage.Root
            SettingsRoutes.ChatAccount -> SettingsPage.ChatAccountDetail
            SettingsRoutes.ChatAccountWallpaper -> SettingsPage.ChatAccountWallpaper
            SettingsRoutes.Sync -> SettingsPage.Sync
            SettingsRoutes.SyncLog -> SettingsPage.SyncLog
            SettingsRoutes.RemoteSenders -> SettingsPage.RemoteSenders
            SettingsRoutes.Encryption -> SettingsPage.Encryption
            SettingsRoutes.Calendars -> SettingsPage.Calendars
            SettingsRoutes.Theme -> SettingsPage.Theme
            SettingsRoutes.ConversationToolbar -> SettingsPage.ConversationToolbar
            SettingsRoutes.Advanced -> SettingsPage.Advanced
            else -> SettingsPage.Root
        }
    LaunchedEffect(initialGeneral) {
        if (initialGeneral) {
            directOpenRoute = SettingsRoutes.General
            settingsNavController.navigate(SettingsRoutes.General) {
                launchSingleTop = true
            }
            onConsumeInitialGeneral()
        }
    }
    LaunchedEffect(initialAccountId) {
        if (!initialAccountId.isNullOrBlank()) {
            selectedSettingsAccountId = initialAccountId
            focusAccountProxy = initialAccountProxy
            directOpenRoute = SettingsRoutes.Account
            settingsNavController.navigate(SettingsRoutes.Account) {
                launchSingleTop = true
            }
            onConsumeInitialAccount()
        }
    }
    // The main page then scrolls to them.
    LaunchedEffect(initialChatAccounts) {
        if (initialChatAccounts) settingsNavController.popBackStack(SettingsRoutes.Root, inclusive = false)
    }
    LaunchedEffect(initialKanbanBoardId) {
        if (!initialKanbanBoardId.isNullOrBlank()) {
            selectedSettingsBoardId = initialKanbanBoardId
            directOpenRoute = SettingsRoutes.KanbanBoard
            settingsNavController.navigate(SettingsRoutes.KanbanBoard) {
                launchSingleTop = true
            }
            onConsumeInitialKanbanBoard()
        }
    }
    if (showLanguagePicker) {
        LanguagePickerDialog(
            currentTag = appLanguageTag,
            onSelect = onAppLanguageChange,
            onDismiss = { showLanguagePicker = false },
        )
    }
    if (showAppTextSize) {
        AppTextSizeDialog(
            scale = appFontScale,
            onScaleChange = onAppFontScaleChange,
            onDismiss = { showAppTextSize = false },
        )
    }
    if (showMessageTextSize) {
        MessageTextSizeDialog(
            scale = messageFontScale,
            onScaleChange = onMessageFontScaleChange,
            onDismiss = { showMessageTextSize = false },
        )
    }
    val handleBack: () -> Unit = {
        val editor = ruleEditor
        if (page == SettingsPage.Rules && editor != null) {
            editor.close()
        } else if (settingsBackStackEntry?.destination?.route == directOpenRoute) {
            directOpenRoute = null
            onBack()
        } else if (!settingsNavController.popBackStack()) {
            onBack()
        }
    }
    BackHandler(onBack = handleBack)
    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        snackbarHost = snackbarHost,
        topBar = {
            TopAppBar(
                colors = canvasAppBarColors(),
                title = {
                    Text(settingsPageTitle(page, ruleEditor?.title))
                },
                navigationIcon = {
                    IconButton(onClick = handleBack) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = tr("buttons.back"))
                    }
                },
                actions = {
                    if (page == SettingsPage.SyncLog) {
                        IconButton(onClick = onShareDiagnosticLog) {
                            Icon(Icons.AutoMirrored.Filled.Send, contentDescription = tr("settings.shareSyncLog"))
                        }
                    }
                },
            )
        },
    ) { innerPadding ->
        NavHost(
            navController = settingsNavController,
            startDestination = SettingsRoutes.Root,
            // The settings lists scroll on under the navigation bar; the pages
            // that are not one stop at it themselves.
            modifier =
                Modifier
                    .fillMaxSize()
                    .padding(innerPadding.withoutBottom())
                    .consumeWindowInsets(innerPadding.withoutBottom())
                    .imePadding(),
        ) {
            composable(SettingsRoutes.General) {
                SettingsGeneralPage(
                    themeChoice = themeChoice,
                    systemDark = systemDark,
                    onOpenTheme = { settingsNavController.navigate(SettingsRoutes.Theme) },
                    appLanguageTag = appLanguageTag,
                    onOpenLanguage = { showLanguagePicker = true },
                    appFontScale = appFontScale,
                    onOpenAppTextSize = { showAppTextSize = true },
                    showSenderImages = showSenderImages,
                    onToggleSenderImages = onToggleSenderImages,
                    showThreadAvatars = showThreadAvatars,
                    onToggleThreadAvatars = onToggleThreadAvatars,
                    threadPreviewLine = threadPreviewLine,
                    onToggleThreadPreviewLine = onToggleThreadPreviewLine,
                    showUnreadBadges = showUnreadBadges,
                    onToggleUnreadBadges = onToggleUnreadBadges,
                    startScreenLabel = startScreenLabel,
                    onOpenStartScreen = onOpenStartScreen,
                    showUnifiedInboxNav = showUnifiedInboxNav,
                    onToggleUnifiedInboxNav = onToggleUnifiedInboxNav,
                    kanbanColumnWidth = kanbanColumnWidth,
                    onCycleKanbanColumnWidth = onCycleKanbanColumnWidth,
                    appProxy = appProxy,
                    onSaveAppProxy = onSaveAppProxy,
                    notificationsNeedPermission = notificationsNeedPermission,
                    onEnableNotifications = onEnableNotifications,
                    supportsBackgroundPush = supportsBackgroundPush,
                    liveMailPushEnabled = liveMailPushEnabled,
                    onToggleLiveMailPush = onToggleLiveMailPush,
                    notificationActions = notificationActions,
                    onToggleNotificationAction = onToggleNotificationAction,
                    quietHours = quietHours,
                    onSaveQuietHours = onSaveQuietHours,
                    backgroundSyncEnabled = backgroundSyncEnabled,
                    onToggleBackgroundSync = onToggleBackgroundSync,
                    onRefreshBackground = onRefreshBackground,
                    onOpenSyncLog = { settingsNavController.navigate(SettingsRoutes.SyncLog) },
                    pollIntervalMinutes = pollIntervalMinutes,
                    onCyclePollInterval = onCyclePollInterval,
                    storageUsage = storageUsage,
                    storageBusy = storageBusy,
                    storageClearConfirming = storageClearConfirming,
                    onRefreshStorage = onRefreshStorage,
                    onClearStorageCache = onClearStorageCache,
                    onExportBackup = onExportBackup,
                    onRestoreBackup = onRestoreBackup,
                    backupBusy = backupBusy,
                    focusProxy = directOpenRoute == SettingsRoutes.General,
                    modifier = Modifier.fillMaxSize(),
                )
            }

            composable(SettingsRoutes.Messages) {
                SettingsMessagesPage(
                    markAsReadAfter = markAsReadAfter,
                    onMarkAsReadAfterChange = onMarkAsReadAfterChange,
                    mailTranslationEngine = mailTranslationEngine,
                    onMailTranslationEngineChange = onMailTranslationEngineChange,
                    conversationLayout = conversationLayout,
                    onToggleConversationLayout = onToggleConversationLayout,
                    messageFontScale = messageFontScale,
                    onOpenMessageTextSize = { showMessageTextSize = true },
                    darkMailBodies = darkMailBodies,
                    onToggleDarkMailBodies = onToggleDarkMailBodies,
                    longMessages = longMessages,
                    onLongMessagesChange = onLongMessagesChange,
                    pullToClose = pullToClose,
                    onTogglePullToClose = onTogglePullToClose,
                    autoFitMessages = autoFitMessages,
                    onToggleAutoFitMessages = onToggleAutoFitMessages,
                    scrollLongHtmlMessages = scrollLongHtmlMessages,
                    onToggleScrollLongHtmlMessages = onToggleScrollLongHtmlMessages,
                    conversationFooter = conversationFooter,
                    onConversationFooterChange = onConversationFooterChange,
                    swipeStartToEndAction = swipeStartToEndAction,
                    onSwipeStartToEndActionChange = onSwipeStartToEndActionChange,
                    swipeEndToStartAction = swipeEndToStartAction,
                    onSwipeEndToStartActionChange = onSwipeEndToStartActionChange,
                    swipeMessageToReply = swipeMessageToReply,
                    onToggleSwipeMessageToReply = onToggleSwipeMessageToReply,
                    conversationToolbarCount = conversationToolbar.size,
                    onOpenConversationToolbar = { settingsNavController.navigate(SettingsRoutes.ConversationToolbar) },
                    remoteImageSenderCount = remoteImageSenders.size,
                    onOpenRemoteSenders = { settingsNavController.navigate(SettingsRoutes.RemoteSenders) },
                    detectOneTimeCodes = detectOneTimeCodes,
                    onToggleDetectOneTimeCodes = onToggleDetectOneTimeCodes,
                    onOpenTags = onOpenTags,
                    modifier = Modifier.fillMaxSize(),
                )
            }

            composable(SettingsRoutes.Rules) {
                // The navigation's own Back goes before the page's, and would
                // leave the rules along with the one being edited.
                BackHandler(enabled = ruleEditor != null) { ruleEditor?.close?.invoke() }
                rulesPage(Modifier.fillMaxSize().navigationBarsPadding()) { ruleEditor = it }
            }

            composable(SettingsRoutes.Composer) {
                SettingsComposerPage(
                    sendShortcutMode = sendShortcutMode,
                    onToggleSendShortcut = onToggleSendShortcut,
                    quoteReplies = quoteReplies,
                    onToggleQuoteReplies = onToggleQuoteReplies,
                    suggestContactsFrom = suggestContactsFrom,
                    onSuggestContactsFromChange = onSuggestContactsFromChange,
                    suggestDeviceContacts = suggestDeviceContacts,
                    deviceContactsRefused = deviceContactsRefused,
                    onSuggestDeviceContactsChange = onSuggestDeviceContactsChange,
                    appSignatureHtml = appSignatureHtml,
                    onSaveAppSignature = onSaveAppSignature,
                    modifier = Modifier.fillMaxSize(),
                )
            }

            composable(SettingsRoutes.Theme) {
                ThemePickerPage(
                    choice = themeChoice,
                    systemDark = systemDark,
                    onChange = onThemeChoiceChange,
                    customThemes = customThemes,
                    onImportCustomTheme = onImportCustomTheme,
                    onDeleteCustomTheme = onDeleteCustomTheme,
                    onShareCustomTheme = onShareCustomTheme,
                    modifier = Modifier.fillMaxSize().navigationBarsPadding(),
                )
            }

            composable(SettingsRoutes.ConversationToolbar) {
                ConversationToolbarPage(
                    pinned = conversationToolbar,
                    onChange = onConversationToolbarChange,
                    modifier = Modifier.fillMaxSize(),
                )
            }

            composable(SettingsRoutes.RemoteSenders) {
                RemoteSendersPage(
                    senders = remoteImageSenders,
                    onAddSender = onAddRemoteImageSender,
                    onRemoveSender = onRemoveRemoteImageSender,
                    modifier = Modifier.fillMaxSize().navigationBarsPadding(),
                )
            }

            composable(SettingsRoutes.Encryption) {
                EncryptionSettingsPage(Modifier.fillMaxSize(), syncRevision = encryptionRevision)
            }

            composable(SettingsRoutes.Calendars) {
                calendarsPage(Modifier.fillMaxSize())
            }

            composable(SettingsRoutes.Account) {
                BackHandler(enabled = directOpenRoute == SettingsRoutes.Account) {
                    directOpenRoute = null
                    onBack()
                }
                val account = selectedSettingsAccountId?.let { id -> accounts.firstOrNull { it.id == id } }
                if (account == null) {
                    LaunchedEffect(Unit) { settingsNavController.popBackStack(SettingsRoutes.Root, inclusive = false) }
                } else {
                    val accountIndex = accounts.indexOfFirst { it.id == account.id }
                    SettingsAccountDetailPage(
                        account = account,
                        canMoveUp = accountIndex > 0,
                        canMoveDown = accountIndex >= 0 && accountIndex < accounts.lastIndex,
                        showInNavigation = account.id !in hiddenNavigationAccountIds,
                        onSave = {
                            displayName,
                            senderName,
                            avatarUrl,
                            wallpaperPresetId,
                            loadRemoteImages,
                            conversationHtml,
                            includedInUnified,
                            showInNavigation,
                            muted,
                            paused,
                            interval,
                            aliases,
                            ->
                            onSaveAccountSettings(
                                account,
                                displayName,
                                senderName,
                                avatarUrl,
                                wallpaperPresetId,
                                loadRemoteImages,
                                conversationHtml,
                                includedInUnified,
                                showInNavigation,
                                muted,
                                paused,
                                interval,
                                aliases,
                            )
                        },
                        onSaveProxy = { spec -> onSaveAccountProxy(account, spec) },
                        onSaveServerSettings = { draft -> onSaveAccountServerSettings(account, draft) },
                        onSaveSignature = { spec -> onSaveAccountSignature(account, spec) },
                        onSaveColor = { color -> onSaveAccountColor(account, color) },
                        inviteCalendars = inviteCalendars,
                        appInviteCalendar = appInviteCalendar,
                        localCalendarOn = localCalendarOn,
                        onSaveInviteCalendar = { calendar -> onSaveAccountInviteCalendar(account, calendar) },
                        onSaveComposeDefaults = { defaults -> onSaveAccountComposeDefaults(account, defaults) },
                        onSaveRssRetention = { limit -> onSaveAccountRssRetention(account, limit) },
                        onPickAvatar = { onPickAccountAvatar(account) },
                        onOpenWallpaper = { settingsNavController.navigate(SettingsRoutes.AccountWallpaper) },
                        onMoveUp = { onMoveAccountUp(account) },
                        onMoveDown = { onMoveAccountDown(account) },
                        deviceSync = deviceSync,
                        encryptionRevision = encryptionRevision,
                        onFinishSyncSetup = { onFinishSyncSetup(account) },
                        onRemove = { onlyThisDevice -> onRemoveAccount(account, onlyThisDevice) },
                        focusProxy = focusAccountProxy && directOpenRoute == SettingsRoutes.Account,
                        folders = foldersByAccount[account.id].orEmpty(),
                        onRequestFolders = { onRequestAccountFolders(account) },
                        onSetFolderNotify = onSetFolderNotify,
                        modifier = Modifier.fillMaxSize(),
                    )
                }
            }

            composable(SettingsRoutes.KanbanBoard) {
                BackHandler(enabled = directOpenRoute == SettingsRoutes.KanbanBoard) {
                    directOpenRoute = null
                    onBack()
                }
                val board = selectedSettingsBoardId?.let { id -> kanbanBoards.firstOrNull { it.id == id } }
                if (board == null) {
                    LaunchedEffect(Unit) { settingsNavController.popBackStack(SettingsRoutes.Root, inclusive = false) }
                } else {
                    SettingsKanbanBoardDetailPage(
                        board = board,
                        onSave = { name, avatarUrl, wallpaperPresetId, wallpaperUrl ->
                            onSaveKanbanBoard(board, name, avatarUrl, wallpaperPresetId, wallpaperUrl)
                        },
                        onPickAvatar = { onPickKanbanBoardAvatar(board) },
                        onOpenWallpaper = { settingsNavController.navigate(SettingsRoutes.KanbanBoardWallpaper) },
                        onDelete = {
                            onDeleteKanbanBoard(board)
                            settingsNavController.popBackStack(SettingsRoutes.Root, inclusive = false)
                        },
                        modifier = Modifier.fillMaxSize(),
                    )
                }
            }

            composable(SettingsRoutes.AccountWallpaper) {
                val account = selectedSettingsAccountId?.let { id -> accounts.firstOrNull { it.id == id } }
                if (account == null) {
                    LaunchedEffect(Unit) { settingsNavController.popBackStack(SettingsRoutes.Root, inclusive = false) }
                } else {
                    WallpaperPickerPage(
                        selected = if (account.chatWallpaperKind == "custom") "__custom" else account.chatWallpaperPresetId,
                        previewPresetId = account.chatWallpaperPresetId,
                        previewCustomUrl = if (account.chatWallpaperKind == "custom") account.chatWallpaperUrl else "",
                        onSelect = { presetId ->
                            onSaveAccountSettings(
                                account,
                                account.displayName,
                                account.senderName,
                                account.avatarUrl,
                                presetId,
                                account.loadRemoteImages,
                                account.conversationHtml,
                                account.includedInUnified,
                                account.id !in hiddenNavigationAccountIds,
                                account.muted,
                                account.paused,
                                account.rssSyncIntervalMinutes,
                                account.aliases.joinToString("\n") { alias ->
                                    if (alias.name.isBlank()) alias.email else "${alias.email}, ${alias.name}"
                                },
                            )
                        },
                        onUpload = { onPickAccountWallpaper(account) },
                        modifier = Modifier.fillMaxSize().navigationBarsPadding(),
                    )
                }
            }

            composable(SettingsRoutes.ChatAccount) {
                val account = selectedChatAccountId?.let { chats.account(it) }
                if (account == null) {
                    LaunchedEffect(Unit) { settingsNavController.popBackStack(SettingsRoutes.Root, inclusive = false) }
                } else {
                    ChatAccountSettingsPage(
                        chats = chats,
                        account = account,
                        showInNavigation = account.id !in hiddenNavigationAccountIds,
                        onShowInNavigationChange = { onChatNavigationChange(account.id, it) },
                        onSignIn = onChatSignIn,
                        onOpenWallpaper = { settingsNavController.navigate(SettingsRoutes.ChatAccountWallpaper) },
                        onDialog = onChatDialog,
                        modifier = Modifier.fillMaxSize(),
                    )
                }
            }

            composable(SettingsRoutes.ChatAccountWallpaper) {
                val account = selectedChatAccountId?.let { chats.account(it) }
                if (account == null) {
                    LaunchedEffect(Unit) { settingsNavController.popBackStack(SettingsRoutes.Root, inclusive = false) }
                } else {
                    WallpaperPickerPage(
                        selected = if (account.wallpaperUrl.isNotEmpty()) "__custom" else account.wallpaperPreset,
                        previewPresetId = account.wallpaperPreset,
                        previewCustomUrl = account.wallpaperUrl,
                        onSelect = { preset ->
                            chats.scope.launch {
                                chats.setAccount(ChatSetAccountParams(account.id, wallpaper = ChatWallpaper.Preset(preset)))
                            }
                        },
                        onUpload = { onPickChatWallpaper(account.id) },
                        modifier = Modifier.fillMaxSize().navigationBarsPadding(),
                    )
                }
            }

            composable(SettingsRoutes.KanbanBoardWallpaper) {
                val board = selectedSettingsBoardId?.let { id -> kanbanBoards.firstOrNull { it.id == id } }
                if (board == null) {
                    LaunchedEffect(Unit) { settingsNavController.popBackStack(SettingsRoutes.Root, inclusive = false) }
                } else {
                    WallpaperPickerPage(
                        selected = if (board.wallpaperUrl.isNotBlank()) "__custom" else board.wallpaperPresetId,
                        previewPresetId = board.wallpaperPresetId,
                        previewCustomUrl = board.wallpaperUrl,
                        onSelect = { presetId ->
                            onSaveKanbanBoard(board, board.name, board.avatarUrl, presetId, "")
                        },
                        onUpload = { onPickKanbanBoardWallpaper(board) },
                        modifier = Modifier.fillMaxSize().navigationBarsPadding(),
                    )
                }
            }

            composable(SettingsRoutes.Sync) {
                syncPage(Modifier.fillMaxSize())
            }

            composable(SettingsRoutes.SyncLog) {
                // The log is a file read: keep it off the UI thread.
                val logLines by produceState<List<String>?>(null) {
                    value = withContext(ioDispatcher) { diagnosticLogLines(readDiagnosticLog()) }
                }
                SettingsSyncLogPage(
                    logLines = logLines,
                    modifier = Modifier.fillMaxSize().navigationBarsPadding(),
                )
            }

            composable(SettingsRoutes.Advanced) {
                SettingsAdvancedPage(
                    Modifier.fillMaxSize(),
                    onOpenSync = { settingsNavController.navigate(SettingsRoutes.Sync) },
                )
            }

            composable(SettingsRoutes.Root) {
                SettingsRootPage(
                    accounts = accounts,
                    hiddenNavigationAccountIds = hiddenNavigationAccountIds,
                    kanbanBoards = kanbanBoards,
                    chats = chats,
                    onOpen = { settingsNavController.navigate(it) },
                    onOpenBoard = {
                        selectedSettingsBoardId = it
                        settingsNavController.navigate(SettingsRoutes.KanbanBoard)
                    },
                    onAddBoard = {
                        selectedSettingsBoardId = onCreateKanbanBoard()
                        settingsNavController.navigate(SettingsRoutes.KanbanBoard)
                    },
                    onOpenAccount = {
                        selectedSettingsAccountId = it
                        settingsNavController.navigate(SettingsRoutes.Account)
                    },
                    onAddMailAccount = onAddMailAccount,
                    onOpenChatAccount = {
                        selectedChatAccountId = it
                        settingsNavController.navigate(SettingsRoutes.ChatAccount)
                    },
                    onAddChatAccount = { onChatSignIn("") },
                    onAddFeedAccount = onAddFeedAccount,
                    initialChatAccounts = initialChatAccounts,
                    onConsumeInitialChatAccounts = onConsumeInitialChatAccounts,
                    modifier = Modifier.fillMaxSize(),
                )
            }
        }
    }
}

@Composable
private fun settingsPageTitle(
    page: SettingsPage,
    ruleTitle: String?,
): String =
    when (page) {
        SettingsPage.Root -> tr("settings.label")
        SettingsPage.General -> tr("settings.sections.general")
        SettingsPage.Messages -> tr("settings.sections.messages")
        SettingsPage.Composer -> tr("settings.sections.composer")
        SettingsPage.Rules -> ruleTitle ?: tr("rules.title")
        is SettingsPage.AccountDetail -> tr("settings.account.account")
        is SettingsPage.AccountWallpaper -> tr("settings.account.chatBackground")
        is SettingsPage.KanbanBoardDetail -> tr("kanban.board.label")
        is SettingsPage.KanbanBoardWallpaper -> tr("settings.account.chatBackground")
        SettingsPage.ChatAccountDetail -> tr("settings.account.account")
        SettingsPage.ChatAccountWallpaper -> tr("settings.account.chatBackground")
        SettingsPage.Sync -> tr("sync.title")
        SettingsPage.SyncLog -> tr("settings.viewSyncLog")
        SettingsPage.RemoteSenders -> tr("settings.privacy.remoteSenders")
        SettingsPage.Encryption -> tr("crypto.peers.nav")
        SettingsPage.Calendars -> tr("settings.calendars.nav")
        SettingsPage.Theme -> tr("common.theme")
        SettingsPage.ConversationToolbar -> tr("settings.appearance.conversationToolbar")
        SettingsPage.Advanced -> tr("settings.sections.advanced")
    }

private sealed class SettingsPage {
    data object Root : SettingsPage()

    data object General : SettingsPage()

    data object Messages : SettingsPage()

    data object Composer : SettingsPage()

    data object Rules : SettingsPage()

    data object RemoteSenders : SettingsPage()

    data object Encryption : SettingsPage()

    data object Calendars : SettingsPage()

    data object Theme : SettingsPage()

    data object ConversationToolbar : SettingsPage()

    data class AccountDetail(
        val accountId: String,
    ) : SettingsPage()

    data class AccountWallpaper(
        val accountId: String,
    ) : SettingsPage()

    data class KanbanBoardDetail(
        val boardId: String,
    ) : SettingsPage()

    data class KanbanBoardWallpaper(
        val boardId: String,
    ) : SettingsPage()

    data object ChatAccountDetail : SettingsPage()

    data object ChatAccountWallpaper : SettingsPage()

    data object Sync : SettingsPage()

    data object SyncLog : SettingsPage()

    data object Advanced : SettingsPage()
}

internal object SettingsRoutes {
    const val Root = "settings/root"
    const val General = "settings/general"
    const val Messages = "settings/messages"
    const val Composer = "settings/composer"
    const val Rules = "settings/rules"
    const val Account = "settings/account"
    const val AccountWallpaper = "settings/account-wallpaper"
    const val ChatAccount = "settings/chat-account"
    const val ChatAccountWallpaper = "settings/chat-account-wallpaper"
    const val KanbanBoard = "settings/kanban-board"
    const val KanbanBoardWallpaper = "settings/kanban-board-wallpaper"
    const val Sync = "settings/sync"
    const val Advanced = "settings/advanced"
    const val SyncLog = "settings/sync-log"
    const val RemoteSenders = "settings/remote-senders"
    const val Encryption = "settings/encryption"
    const val Calendars = "settings/calendars"
    const val Theme = "settings/theme"
    const val ConversationToolbar = "settings/conversation-toolbar"
}
