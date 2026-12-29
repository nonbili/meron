package jp.nonbili.meron.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Chat
import androidx.compose.material.icons.automirrored.filled.Reply
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.AccountCircle
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.BugReport
import androidx.compose.material.icons.filled.Checklist
import androidx.compose.material.icons.filled.Contacts
import androidx.compose.material.icons.filled.DarkMode
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Event
import androidx.compose.material.icons.filled.FilterList
import androidx.compose.material.icons.filled.FitScreen
import androidx.compose.material.icons.filled.FormatQuote
import androidx.compose.material.icons.filled.FormatSize
import androidx.compose.material.icons.filled.HideImage
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.Inbox
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.MarkEmailUnread
import androidx.compose.material.icons.filled.Notifications
import androidx.compose.material.icons.filled.PushPin
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Restore
import androidx.compose.material.icons.filled.RssFeed
import androidx.compose.material.icons.filled.Save
import androidx.compose.material.icons.filled.Sell
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Star
import androidx.compose.material.icons.filled.SwipeLeft
import androidx.compose.material.icons.filled.SwipeRight
import androidx.compose.material.icons.filled.SwipeVertical
import androidx.compose.material.icons.filled.Timer
import androidx.compose.material.icons.filled.Translate
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.UnfoldMore
import androidx.compose.material.icons.filled.ViewHeadline
import androidx.compose.material.icons.filled.ViewKanban
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.backhandler.BackHandler
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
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
import jp.nonbili.meron.shared.accountSummaryIsRss
import jp.nonbili.meron.shared.protocol.ChatSetAccountParams
import jp.nonbili.meron.shared.protocol.ChatWallpaper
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
    onSaveAccountInviteCalendar: (AccountSummary, String?) -> Unit,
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
                    Text(
                        when (page) {
                            SettingsPage.Root -> tr("settings.label")
                            SettingsPage.General -> tr("settings.sections.general")
                            SettingsPage.Messages -> tr("settings.sections.messages")
                            SettingsPage.Composer -> tr("settings.sections.composer")
                            SettingsPage.Rules -> ruleEditor?.title ?: tr("rules.title")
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
                        },
                    )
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
                        onSaveInviteCalendar = { calendar -> onSaveAccountInviteCalendar(account, calendar) },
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
                // Mirrors the desktop Settings sidebar: General, Messages,
                // Composer, Rules, Calendars & tasks and Encryption, then Kanban
                // boards, Mail accounts, Chat accounts, and Feed accounts.
                val mailAccounts = accounts.filter { !accountSummaryIsRss(it) }
                val feedAccounts = accounts.filter { accountSummaryIsRss(it) }
                val chatAccounts = chats.accounts
                val chatServices = chats.services
                val rootListState = rememberLazyListState()
                // Where the list has them, as it was last put together.
                val chatAccountsIndex = remember { intArrayOf(0) }
                SettingsList(Modifier.fillMaxSize().appScrollbar(rootListState), state = rootListState) {
                    item {
                        SettingsRow(
                            icon = Icons.Filled.Settings,
                            title = tr("settings.sections.general"),
                            subtitle = null,
                            onClick = { settingsNavController.navigate(SettingsRoutes.General) },
                        )
                    }
                    item {
                        SettingsRow(
                            icon = Icons.AutoMirrored.Filled.Chat,
                            title = tr("settings.sections.messages"),
                            subtitle = null,
                            onClick = { settingsNavController.navigate(SettingsRoutes.Messages) },
                        )
                    }
                    item {
                        SettingsRow(
                            icon = Icons.Filled.Edit,
                            title = tr("settings.sections.composer"),
                            subtitle = null,
                            onClick = { settingsNavController.navigate(SettingsRoutes.Composer) },
                        )
                    }
                    item {
                        SettingsRow(
                            icon = Icons.Filled.FilterList,
                            title = tr("rules.title"),
                            subtitle = null,
                            onClick = { settingsNavController.navigate(SettingsRoutes.Rules) },
                        )
                    }
                    item {
                        SettingsRow(
                            icon = Icons.Filled.Event,
                            title = tr("settings.calendars.nav"),
                            subtitle = null,
                            onClick = { settingsNavController.navigate(SettingsRoutes.Calendars) },
                        )
                    }
                    item {
                        SettingsRow(
                            icon = Icons.Filled.Lock,
                            title = tr("crypto.peers.nav"),
                            subtitle = null,
                            onClick = { settingsNavController.navigate(SettingsRoutes.Encryption) },
                        )
                    }
                    // What few use, folded into a page: syncing devices, and
                    // Meron servers, as on the desktop.
                    item {
                        SettingsRow(
                            icon = Icons.Filled.Tune,
                            title = tr("settings.sections.advanced"),
                            onClick = { settingsNavController.navigate(SettingsRoutes.Advanced) },
                        )
                    }
                    section(tr("settings.sections.kanbanBoards"))
                    if (kanbanBoards.isEmpty()) item { SettingsEmptyLabel(tr("settings.sections.noBoards")) }
                    items(kanbanBoards, key = { it.id }) { board ->
                        SettingsRow(
                            icon = Icons.Filled.ViewKanban,
                            leading = { KanbanBoardTile(board, 40.dp) },
                            title = board.name,
                            subtitle = tr("settings.kanban.boardColumns", mapOf("count" to board.columns.size)),
                            onClick = {
                                selectedSettingsBoardId = board.id
                                settingsNavController.navigate(SettingsRoutes.KanbanBoard)
                            },
                        )
                    }
                    item {
                        SettingsRow(
                            icon = Icons.Filled.Add,
                            title = tr("kanban.actions.addBoard"),
                            subtitle = null,
                            onClick = {
                                selectedSettingsBoardId = onCreateKanbanBoard()
                                settingsNavController.navigate(SettingsRoutes.KanbanBoard)
                            },
                        )
                    }
                    section(tr("settings.sections.mailAccounts"))
                    if (mailAccounts.isEmpty()) {
                        item { SettingsEmptyLabel(tr("settings.sections.noMailAccounts")) }
                    } else {
                        items(mailAccounts, key = { it.id }) { account ->
                            SettingsAccountRow(
                                account = account,
                                hidden = account.id in hiddenNavigationAccountIds,
                                onClick = {
                                    selectedSettingsAccountId = account.id
                                    settingsNavController.navigate(SettingsRoutes.Account)
                                },
                            )
                        }
                    }
                    item {
                        SettingsRow(
                            icon = Icons.Filled.Add,
                            title = tr("settings.account.addMailAccount"),
                            subtitle = null,
                            onClick = onAddMailAccount,
                        )
                    }
                    // Not where there are no chat services.
                    if (chatServices.isNotEmpty() || chatAccounts.isNotEmpty()) {
                        chatAccountsIndex[0] = entries.size
                        ChatAccountsSection(
                            accounts = chatAccounts,
                            canAdd = chatServices.isNotEmpty(),
                            onOpen = {
                                selectedChatAccountId = it
                                settingsNavController.navigate(SettingsRoutes.ChatAccount)
                            },
                            onAdd = { onChatSignIn("") },
                        )
                    }
                    section(tr("settings.sections.feedAccounts"))
                    if (feedAccounts.isEmpty()) {
                        item { SettingsEmptyLabel(tr("settings.sections.noFeedAccounts")) }
                    } else {
                        items(feedAccounts, key = { it.id }) { account ->
                            SettingsAccountRow(
                                account = account,
                                hidden = account.id in hiddenNavigationAccountIds,
                                fallbackTitle = tr("accounts.rssAtomFeeds"),
                                showAccountIdFallback = false,
                                showDefaultSubtitle = false,
                                onClick = {
                                    selectedSettingsAccountId = account.id
                                    settingsNavController.navigate(SettingsRoutes.Account)
                                },
                            )
                        }
                    }
                    item {
                        SettingsRow(
                            icon = Icons.Filled.Add,
                            title = tr("mobile.accounts.addRssAccount"),
                            subtitle = null,
                            onClick = onAddFeedAccount,
                        )
                    }
                }
                LaunchedEffect(initialChatAccounts) {
                    if (initialChatAccounts) {
                        rootListState.scrollToItem(chatAccountsIndex[0])
                        onConsumeInitialChatAccounts()
                    }
                }
            }
        }
    }
}

/** In-app viewer for the on-device diagnostic log, so a user can inspect what
 *  happened before deciding to share it (sharing lives in the top bar). */
@Composable
private fun SettingsSyncLogPage(
    logLines: List<String>?,
    modifier: Modifier = Modifier,
) {
    val listState = rememberLazyListState()
    // The newest entries are at the end; start there.
    LaunchedEffect(logLines) {
        if (!logLines.isNullOrEmpty()) listState.scrollToItem(logLines.lastIndex)
    }
    when {
        logLines == null -> {
            Box(modifier)
        }

        logLines.isEmpty() -> {
            Text(tr("settings.syncLogEmpty"), color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = modifier.padding(16.dp))
        }

        else -> {
            SelectionContainer {
                LazyColumn(
                    modifier.appScrollbar(listState),
                    state = listState,
                    contentPadding = PaddingValues(16.dp),
                ) {
                    items(logLines) { line ->
                        Text(line, style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace)
                    }
                }
            }
        }
    }
}

private const val MAX_LOG_LINE_CHARS = 2_000

/** One row per log line, each capped so a runaway line can't stall layout. */
internal fun diagnosticLogLines(text: String): List<String> =
    text
        .trimEnd()
        .lines()
        .takeIf { it.any { line -> line.isNotBlank() } }
        ?.map { if (it.length > MAX_LOG_LINE_CHARS) it.take(MAX_LOG_LINE_CHARS) + "…" else it }
        .orEmpty()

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

private object SettingsRoutes {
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

// Appearance, Side navigation, Kanban, Network, Sync & notifications and Data
// in one scrollable page; how mail is read and written have pages of their own.
@Composable
internal fun SettingsGeneralPage(
    themeChoice: ThemeChoice,
    systemDark: Boolean,
    onOpenTheme: () -> Unit,
    appLanguageTag: String,
    onOpenLanguage: () -> Unit,
    appFontScale: Int,
    onOpenAppTextSize: () -> Unit,
    showSenderImages: Boolean,
    onToggleSenderImages: () -> Unit,
    showThreadAvatars: Boolean,
    onToggleThreadAvatars: () -> Unit,
    threadPreviewLine: Boolean,
    onToggleThreadPreviewLine: () -> Unit,
    showUnreadBadges: Boolean,
    onToggleUnreadBadges: () -> Unit,
    startScreenLabel: String,
    onOpenStartScreen: () -> Unit,
    showUnifiedInboxNav: Boolean,
    onToggleUnifiedInboxNav: () -> Unit,
    kanbanColumnWidth: Int,
    onCycleKanbanColumnWidth: () -> Unit,
    appProxy: ProxySpec,
    onSaveAppProxy: (ProxySpec) -> Unit,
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
    onOpenSyncLog: () -> Unit,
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
    focusProxy: Boolean = false,
    modifier: Modifier = Modifier,
) {
    // The Network label: Appearance (label + 6 rows), Side navigation (label +
    // 2 rows) and Kanban (label + 1 row) come before it on every platform.
    val proxyIndex = 12
    val listState = rememberLazyListState(initialFirstVisibleItemIndex = if (focusProxy) proxyIndex else 0)
    SettingsList(modifier.appScrollbar(listState), state = listState) {
        section(tr("settings.pages.appearance"))
        item {
            // The preview is what is painted now; while following the system
            // the label names both picks.
            val displayedAppearanceMode = themeChoice.resolve(systemDark)
            val themeLabel =
                if (themeChoice.followSystem) "${themeChoice.light.label} / ${themeChoice.dark.label}" else displayedAppearanceMode.label
            SettingsRow(
                icon = Icons.Filled.Visibility,
                title = tr("common.theme"),
                onClick = onOpenTheme,
                trailing = {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(
                            themeLabel,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.widthIn(max = 180.dp),
                        )
                        Box(
                            Modifier
                                .width(44.dp)
                                .clip(RoundedCornerShape(6.dp))
                                .border(1.dp, MaterialTheme.colorScheme.outlineVariant, RoundedCornerShape(6.dp)),
                        ) {
                            ThemePreviewMock(themePreviewColors(displayedAppearanceMode), height = 26.dp)
                        }
                    }
                },
            )
        }
        item {
            SettingsRow(
                icon = Icons.Filled.Settings,
                title = tr("settings.language.label"),
                onClick = onOpenLanguage,
                trailing = {
                    Text(
                        if (appLanguageTag.isBlank()) {
                            tr("settings.language.system")
                        } else {
                            appLanguageDisplayName(appLanguageTag)
                        },
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                },
            )
        }
        item {
            SettingsRow(
                icon = Icons.Filled.Home,
                title = tr("settings.startScreen.label"),
                onClick = onOpenStartScreen,
                trailing = {
                    Text(
                        startScreenLabel,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.widthIn(max = 180.dp),
                    )
                },
            )
        }
        item {
            SettingsRow(
                icon = Icons.Filled.FormatSize,
                title = tr("settings.appearance.textSize"),
                hint = tr("settings.appearance.textSizeHint"),
                onClick = onOpenAppTextSize,
                trailing = {
                    Text(
                        trf("settings.appearance.textSizeValue", appFontScale),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                },
            )
        }
        item {
            SettingsToggleRow(
                icon = Icons.Filled.Visibility,
                title = tr("settings.appearance.showSenderImages"),
                hint = tr("settings.appearance.showSenderImagesHint"),
                checked = showSenderImages,
                onToggle = onToggleSenderImages,
            )
        }
        item {
            SettingsToggleRow(
                icon = Icons.Filled.AccountCircle,
                title = tr("settings.appearance.showThreadAvatars"),
                hint = tr("settings.appearance.showThreadAvatarsHint"),
                checked = showThreadAvatars,
                onToggle = onToggleThreadAvatars,
            )
        }
        item {
            SettingsToggleRow(
                icon = Icons.Filled.ViewHeadline,
                title = tr("settings.appearance.threadPreviewLine"),
                hint = tr("settings.appearance.threadPreviewLineHint"),
                checked = threadPreviewLine,
                onToggle = onToggleThreadPreviewLine,
            )
        }

        section(tr("settings.sections.sideNav"))
        item {
            SettingsToggleRow(
                icon = Icons.Filled.Inbox,
                title = tr("settings.sideNav.showUnifiedInbox"),
                checked = showUnifiedInboxNav,
                onToggle = onToggleUnifiedInboxNav,
            )
        }
        item {
            SettingsToggleRow(
                icon = Icons.Filled.Inbox,
                title = tr("settings.appearance.showUnreadAccountBadge"),
                hint = tr("settings.appearance.showUnreadAccountBadgeHint"),
                checked = showUnreadBadges,
                onToggle = onToggleUnreadBadges,
            )
        }

        section(tr("settings.sections.kanban"))
        item {
            SettingsRow(
                icon = Icons.Filled.ViewKanban,
                title = tr("settings.kanban.columnWidth"),
                onClick = onCycleKanbanColumnWidth,
                trailing = { Text(trf("settings.kanban.columnWidthValue", kanbanColumnWidth), color = MaterialTheme.colorScheme.onSurfaceVariant) },
            )
        }

        section(tr("settings.sections.network"))
        item {
            SettingsProxyRow(
                spec = appProxy,
                accountScoped = false,
                onSave = onSaveAppProxy,
            )
        }

        section(tr("settings.syncNotifications"))
        item {
            SettingsToggleRow(
                icon = Icons.Filled.Refresh,
                title = tr("settings.backgroundSync"),
                hint = tr("settings.backgroundSyncHint"),
                checked = backgroundSyncEnabled,
                onToggle = onToggleBackgroundSync,
            )
        }
        if (supportsBackgroundPush) {
            // Android: a real background channel keeps mail fresh while suspended.
            item {
                SettingsToggleRow(
                    icon = Icons.Filled.MarkEmailUnread,
                    title = tr("settings.liveMailPush"),
                    hint = tr("settings.liveMailPushHint"),
                    checked = liveMailPushEnabled,
                    onToggle = onToggleLiveMailPush,
                )
            }
            item {
                SettingsRow(
                    icon = Icons.Filled.Refresh,
                    title = tr("settings.refreshBackground"),
                    onClick = onRefreshBackground,
                )
            }
            // Android only: iOS notifications carry no buttons.
            item {
                NotificationActionsRow(
                    selected = notificationActions,
                    onToggle = onToggleNotificationAction,
                )
            }
        } else {
            // iOS: no persistent background socket. Offer a foreground poll
            // interval instead; background checks fall back to best-effort.
            item {
                SettingsRow(
                    icon = Icons.Filled.Refresh,
                    title = tr("settings.pollInterval"),
                    hint = tr("settings.pollIntervalHint"),
                    onClick = onCyclePollInterval,
                    trailing = {
                        Text(
                            if (pollIntervalMinutes <= 0) {
                                tr("settings.pollIntervalOff")
                            } else {
                                tr("settings.pollIntervalValue", mapOf("minutes" to pollIntervalMinutes))
                            },
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    },
                )
            }
        }
        // Null until the stored ranges are read.
        quietHours?.let { quietHoursItems(it, onSaveQuietHours) }
        if (notificationsNeedPermission) {
            item {
                SettingsRow(
                    icon = Icons.Filled.MarkEmailUnread,
                    title = tr("mobile.accounts.enableNotifications"),
                    onClick = onEnableNotifications,
                )
            }
        }
        item {
            SettingsRow(
                icon = Icons.Filled.BugReport,
                title = tr("settings.viewSyncLog"),
                hint = tr("settings.syncDiagnosticLogHint"),
                onClick = onOpenSyncLog,
            )
        }

        section(tr("settings.sections.data"))
        item {
            SettingsRow(
                icon = Icons.Filled.Save,
                title = tr("settings.backup.exportTitle"),
                hint = tr("settings.backup.fileHint"),
                onClick = { if (!backupBusy) onExportBackup() },
            )
        }
        item {
            SettingsRow(
                icon = Icons.Filled.Restore,
                title = tr("settings.backup.restoreTitle"),
                subtitle = tr("settings.backup.exportSubtitle"),
                onClick = { if (!backupBusy) onRestoreBackup() },
            )
        }
        item {
            SettingsRow(
                icon = Icons.Filled.Info,
                title = tr("settings.storage.usageTitle"),
                subtitle =
                    storageUsage?.let {
                        trf(
                            "settings.storage.usageSummary",
                            formatBytes(it.cacheBytes),
                            formatBytes(it.dbBytes),
                        )
                    } ?: if (storageBusy) tr("common.loading") else tr("settings.storage.tapToRefresh"),
                onClick = onRefreshStorage,
            )
        }
        item {
            SettingsRow(
                icon = Icons.Filled.Delete,
                title = if (storageClearConfirming) tr("mobile.accounts.confirmClearCache") else tr("settings.storage.clearTitle"),
                subtitle = if (storageBusy) tr("settings.storage.working") else tr("settings.storage.clearCachedAttachmentsOnly"),
                onClick = onClearStorageCache,
                trailing = storageUsage?.cacheBytes?.takeIf { it > 0 }?.let { { Text(formatBytes(it)) } },
            )
        }
    }
}

@Composable
private fun markAsReadDelayLabel(seconds: Int): String =
    when (seconds) {
        0 -> tr("settings.messages.markAsReadImmediately")
        -1 -> tr("settings.messages.markAsReadNever")
        else -> tr("settings.messages.markAsReadSeconds", mapOf("count" to seconds))
    }

@Composable
private fun MailTranslationEngineRow(
    selected: MailTranslationEngine,
    onSelect: (MailTranslationEngine) -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    Box {
        SettingsRow(
            icon = Icons.Filled.Translate,
            title = tr("settings.messages.translation"),
            onClick = { menu = true },
            trailing = { Text(selected.label, color = MaterialTheme.colorScheme.onSurfaceVariant) },
        )
        MeronDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
            MailTranslationEngine.entries.forEach { engine ->
                DropdownMenuItem(
                    text = { Text(engine.label) },
                    onClick = {
                        menu = false
                        onSelect(engine)
                    },
                )
            }
        }
    }
}

// How received mail is shown and handled.
@Composable
internal fun SettingsMessagesPage(
    markAsReadAfter: Int,
    onMarkAsReadAfterChange: (Int) -> Unit,
    mailTranslationEngine: MailTranslationEngine?,
    onMailTranslationEngineChange: (MailTranslationEngine) -> Unit,
    conversationLayout: ConversationLayout,
    onToggleConversationLayout: () -> Unit,
    messageFontScale: Int,
    onOpenMessageTextSize: () -> Unit,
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
    conversationToolbarCount: Int,
    onOpenConversationToolbar: () -> Unit,
    remoteImageSenderCount: Int,
    onOpenRemoteSenders: () -> Unit,
    detectOneTimeCodes: Boolean,
    onToggleDetectOneTimeCodes: () -> Unit,
    onOpenTags: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val listState = rememberLazyListState()
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    SettingsList(modifier.appScrollbar(listState), state = listState) {
        section(tr("settings.pages.appearance"))
        item {
            SettingsRow(
                icon = Icons.AutoMirrored.Filled.Chat,
                title = tr("settings.appearance.conversationLayout"),
                hint = tr("settings.appearance.conversationLayoutHint"),
                onClick = onToggleConversationLayout,
                trailing = { Text(conversationLayout.label(), color = MaterialTheme.colorScheme.onSurfaceVariant) },
            )
        }
        item {
            var menu by remember { mutableStateOf(false) }
            Box {
                SettingsRow(
                    icon = Icons.Filled.Timer,
                    title = tr("settings.messages.markAsReadAfter"),
                    onClick = { menu = true },
                    trailing = { Text(markAsReadDelayLabel(markAsReadAfter), color = MaterialTheme.colorScheme.onSurfaceVariant) },
                )
                MeronDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    markAsReadChoices.forEach { seconds ->
                        DropdownMenuItem(
                            text = { Text(markAsReadDelayLabel(seconds)) },
                            onClick = {
                                menu = false
                                onMarkAsReadAfterChange(seconds)
                            },
                        )
                    }
                }
            }
        }
        if (mailTranslationEngine != null) {
            item { MailTranslationEngineRow(mailTranslationEngine, onMailTranslationEngineChange) }
        }
        if (conversationLayout == ConversationLayout.Chat) {
            item {
                var menu by remember { mutableStateOf(false) }
                Box {
                    SettingsRow(
                        icon = Icons.Filled.UnfoldMore,
                        title = tr("settings.appearance.chatLongMessages"),
                        hint = tr("settings.appearance.chatLongMessagesHint"),
                        onClick = { menu = true },
                        trailing = { Text(longMessages.label(), color = MaterialTheme.colorScheme.onSurfaceVariant) },
                    )
                    MeronDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                        LongMessages.entries.forEach { choice ->
                            DropdownMenuItem(
                                text = { Text(choice.label()) },
                                onClick = {
                                    menu = false
                                    onLongMessagesChange(choice)
                                },
                            )
                        }
                    }
                }
            }
        }
        item {
            SettingsRow(
                icon = Icons.Filled.FormatSize,
                title = tr("settings.appearance.messageTextSize"),
                hint = tr("settings.appearance.messageTextSizeHint"),
                onClick = onOpenMessageTextSize,
                trailing = {
                    Text(
                        trf("settings.appearance.textSizeValue", messageFontScale),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                },
            )
        }
        item {
            SettingsToggleRow(
                icon = Icons.Filled.DarkMode,
                title = tr("settings.appearance.darkMessageBodies"),
                hint = tr("settings.appearance.darkMessageBodiesHint"),
                checked = darkMailBodies,
                onToggle = onToggleDarkMailBodies,
            )
        }
        if (MailWebViewFitsWideContent) {
            item {
                SettingsToggleRow(
                    icon = Icons.Filled.FitScreen,
                    title = tr("settings.appearance.autoFitMessages"),
                    hint = tr("settings.appearance.autoFitMessagesHint"),
                    checked = autoFitMessages,
                    onToggle = onToggleAutoFitMessages,
                )
            }
        }
        if (MailWebViewScrollsItself) {
            item {
                SettingsToggleRow(
                    icon = Icons.Filled.UnfoldMore,
                    title = tr("settings.appearance.scrollLongHtmlMessages"),
                    hint = tr("settings.appearance.scrollLongHtmlMessagesHint"),
                    checked = scrollLongHtmlMessages,
                    onToggle = onToggleScrollLongHtmlMessages,
                )
            }
        }
        item {
            SettingsRow(
                icon = Icons.Filled.PushPin,
                title = tr("settings.appearance.conversationToolbar"),
                hint = tr("settings.appearance.conversationToolbarHint"),
                onClick = onOpenConversationToolbar,
                trailing = { Text(conversationToolbarCount.toString(), color = MaterialTheme.colorScheme.onSurfaceVariant) },
            )
        }
        item {
            ConversationFooterRow(conversationFooter, onConversationFooterChange)
        }
        item {
            SettingsToggleRow(
                icon = Icons.Filled.SwipeVertical,
                title = tr("settings.appearance.pullToClose"),
                hint = tr("settings.appearance.pullToCloseHint"),
                checked = pullToClose,
                onToggle = onTogglePullToClose,
            )
        }

        section(tr("settings.sections.swipeActions"))
        // Stored by reading direction, shown by the way the finger moves:
        // right first, which is from the start only left to right.
        item {
            SwipeActionRow(
                icon = Icons.Filled.SwipeRight,
                title = tr("settings.swipe.right"),
                action = if (rtl) swipeEndToStartAction else swipeStartToEndAction,
                onChange = if (rtl) onSwipeEndToStartActionChange else onSwipeStartToEndActionChange,
            )
        }
        item {
            SwipeActionRow(
                icon = Icons.Filled.SwipeLeft,
                title = tr("settings.swipe.left"),
                action = if (rtl) swipeStartToEndAction else swipeEndToStartAction,
                onChange = if (rtl) onSwipeStartToEndActionChange else onSwipeEndToStartActionChange,
            )
        }
        item {
            SettingsToggleRow(
                icon = Icons.AutoMirrored.Filled.Reply,
                title = tr("settings.swipe.messageToReply"),
                hint = tr("settings.swipe.messageToReplyHint"),
                checked = swipeMessageToReply,
                onToggle = onToggleSwipeMessageToReply,
            )
        }

        section(tr("tags.title"))
        item {
            SettingsRow(
                icon = Icons.Filled.Sell,
                title = tr("tags.title"),
                hint = tr("tags.manage.hint"),
                onClick = onOpenTags,
            )
        }

        section(tr("settings.sections.privacy"))
        item {
            SettingsRow(
                icon = Icons.Filled.HideImage,
                title = tr("settings.privacy.remoteSenders"),
                hint = tr("settings.privacy.remoteSendersHint"),
                onClick = onOpenRemoteSenders,
                trailing = {
                    Text(
                        if (remoteImageSenderCount == 0) {
                            tr("settings.privacy.remoteSendersNone")
                        } else {
                            tr("settings.privacy.remoteSendersCount", mapOf("count" to remoteImageSenderCount))
                        },
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                },
            )
        }
        item {
            SettingsToggleRow(
                icon = Icons.Filled.Key,
                title = tr("settings.privacy.detectCodes"),
                hint = tr("settings.privacy.detectCodesHint"),
                checked = detectOneTimeCodes,
                onToggle = onToggleDetectOneTimeCodes,
            )
        }
    }
}

@Composable
internal fun SettingsComposerPage(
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
    appSignatureHtml: String,
    onSaveAppSignature: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val listState = rememberLazyListState()
    SettingsList(modifier.appScrollbar(listState), state = listState) {
        section(tr("settings.sections.general"))
        item {
            SettingsRow(
                icon = Icons.AutoMirrored.Filled.Send,
                title = tr("settings.composer.sendMessageWith"),
                onClick = onToggleSendShortcut,
                trailing = { Text(sendShortcutMode.label(), color = MaterialTheme.colorScheme.onSurfaceVariant) },
            )
        }
        item {
            SettingsToggleRow(
                icon = Icons.Filled.FormatQuote,
                title = tr("settings.composer.quoteReplies"),
                hint = tr("settings.composer.quoteRepliesHint"),
                checked = quoteReplies,
                onToggle = onToggleQuoteReplies,
            )
        }
        item {
            val choices =
                listOf(
                    "everyone" to tr("settings.composer.suggestFromEveryone"),
                    "written" to tr("settings.composer.suggestFromWritten"),
                    "none" to tr("settings.composer.suggestFromNone"),
                )
            var menu by remember { mutableStateOf(false) }
            Box {
                SettingsRow(
                    icon = Icons.Filled.Contacts,
                    title = tr("settings.composer.suggestFrom"),
                    hint = tr("settings.composer.suggestFromHint"),
                    onClick = { menu = true },
                    trailing = {
                        Text(
                            (choices.firstOrNull { it.first == suggestContactsFrom } ?: choices[0]).second,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    },
                )
                Box(Modifier.matchParentSize(), contentAlignment = Alignment.TopEnd) {
                    Box(Modifier.fillMaxHeight().width(0.dp)) {
                        MeronDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                            choices.forEach { (value, label) ->
                                DropdownMenuItem(
                                    text = { Text(label) },
                                    onClick = {
                                        menu = false
                                        onSuggestContactsFromChange(value)
                                    },
                                )
                            }
                        }
                    }
                }
            }
        }
        if (suggestDeviceContacts != null) {
            item {
                SettingsToggleRow(
                    icon = Icons.Filled.Contacts,
                    title = tr("settings.composer.deviceContacts"),
                    hint =
                        tr(
                            if (deviceContactsRefused && !suggestDeviceContacts) {
                                "settings.composer.deviceContactsDenied"
                            } else {
                                "settings.composer.deviceContactsHint"
                            },
                        ),
                    checked = suggestDeviceContacts,
                    onToggle = { onSuggestDeviceContactsChange(!suggestDeviceContacts) },
                )
            }
        }

        section(tr("settings.sections.signature"))
        item {
            SettingsSignatureRow(
                html = appSignatureHtml,
                onSave = onSaveAppSignature,
            )
        }
    }
}

/** What swiping a mail list row one way does, picked from a menu. */
@Composable
private fun SwipeActionRow(
    icon: ImageVector,
    title: String,
    action: SwipeAction,
    onChange: (SwipeAction) -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    Box {
        SettingsRow(
            icon = icon,
            title = title,
            onClick = { menu = true },
            trailing = { Text(action.label(), color = MaterialTheme.colorScheme.onSurfaceVariant) },
        )
        Box(Modifier.matchParentSize(), contentAlignment = Alignment.TopEnd) {
            Box(Modifier.fillMaxHeight().width(0.dp)) {
                MeronDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    SwipeAction.entries.forEach { option ->
                        DropdownMenuItem(
                            text = { Text(option.label()) },
                            onClick = {
                                menu = false
                                if (option != action) onChange(option)
                            },
                        )
                    }
                }
            }
        }
    }
}

/** What sits at the bottom of a conversation, picked from a menu. */
@Composable
private fun ConversationFooterRow(
    footer: ConversationFooter,
    onChange: (ConversationFooter) -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    Box {
        SettingsRow(
            icon = Icons.AutoMirrored.Filled.Reply,
            title = tr("settings.appearance.conversationFooter"),
            hint = tr("settings.appearance.conversationFooterHint"),
            onClick = { menu = true },
            trailing = { Text(footer.label(), color = MaterialTheme.colorScheme.onSurfaceVariant) },
        )
        // A zero-width anchor, as tall as the row, at its end edge: the menu opens
        // below the row (or above it, near the screen bottom) flush with its end.
        Box(Modifier.matchParentSize(), contentAlignment = Alignment.TopEnd) {
            Box(Modifier.fillMaxHeight().width(0.dp)) {
                MeronDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    ConversationFooter.entries.forEach { option ->
                        DropdownMenuItem(
                            text = { Text(option.label()) },
                            onClick = {
                                menu = false
                                if (option != footer) onChange(option)
                            },
                        )
                    }
                }
            }
        }
    }
}

/** A default event alert, picked from a menu. */
@Composable
internal fun AlertDefaultRow(
    title: String,
    hint: String,
    allDay: Boolean,
    lead: Int,
    onChange: (Int) -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    Box {
        SettingsRow(
            icon = Icons.Filled.Notifications,
            title = title,
            hint = hint,
            onClick = { menu = true },
            trailing = { Text(alertLabel(lead, allDay), color = MaterialTheme.colorScheme.onSurfaceVariant) },
        )
        // A zero-width anchor, as tall as the row, at its end edge: the menu opens
        // below the row (or above it, near the screen bottom) flush with its end.
        Box(Modifier.matchParentSize(), contentAlignment = Alignment.TopEnd) {
            Box(Modifier.fillMaxHeight().width(0.dp)) {
                MeronDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    (listOf(NO_ALERT) + alertOptions(allDay)).forEach { option ->
                        DropdownMenuItem(
                            text = { Text(alertLabel(option, allDay)) },
                            onClick = {
                                menu = false
                                if (option != lead) onChange(option)
                            },
                        )
                    }
                }
            }
        }
    }
}

/** Which synced calendar accepted invitations go in, or this device. With
 *  [defaultCalendar] (an account's row), a first choice, null, follows the
 *  app-wide calendar, named after it. */
@Composable
internal fun InviteCalendarRow(
    calendars: List<SyncedCalendar>,
    selected: String?,
    onChange: (String?) -> Unit,
    hint: String = tr("settings.calendar.inviteCalendarHint"),
    defaultCalendar: String? = null,
) {
    var menu by remember { mutableStateOf(false) }
    val device = tr("calendar.onThisDevice")
    val named = calendars.map { it.id to calendarLabel(it) }
    val options =
        buildList<Pair<String?, String>> {
            if (defaultCalendar != null) {
                val name = named.firstOrNull { it.first == defaultCalendar }?.second ?: device
                add(null to tr("calendar.alert.default", mapOf("value" to name)))
            }
            add("" to device)
            addAll(named)
        }
    Box {
        SettingsRow(
            icon = Icons.Filled.Event,
            title = tr("settings.calendar.inviteCalendar"),
            hint = hint,
            onClick = { menu = true },
            trailing = {
                Text(
                    options.firstOrNull { it.first == selected }?.second ?: options.first().second,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.widthIn(max = 160.dp),
                )
            },
        )
        // Anchored as AlertDefaultRow's menu is: below the row, at its end.
        Box(Modifier.matchParentSize(), contentAlignment = Alignment.TopEnd) {
            Box(Modifier.fillMaxHeight().width(0.dp)) {
                MeronDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    options.forEach { (id, label) ->
                        DropdownMenuItem(
                            text = { Text(label) },
                            onClick = {
                                menu = false
                                if (id != selected) onChange(id)
                            },
                        )
                    }
                }
            }
        }
    }
}

private fun notificationActionLabelKey(action: String): String =
    when (action) {
        NOTIFICATION_ACTION_ARCHIVE -> "notification.actionArchive"
        NOTIFICATION_ACTION_MOVE -> "buttons.move"
        NOTIFICATION_ACTION_DELETE -> "notification.actionDelete"
        else -> "notification.actionMarkRead"
    }

/** Picks which buttons a new-mail notification carries. The menu stays open
 *  across taps, since choosing a set usually takes more than one. With as many
 *  chosen as fit, one has to go before another can be added. */
@Composable
private fun NotificationActionsRow(
    selected: Set<String>,
    onToggle: (String) -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    val chosen = notificationActionIds.filter { it in selected }.map { tr(notificationActionLabelKey(it)) }
    Box {
        SettingsRow(
            icon = Icons.Filled.Notifications,
            title = tr("settings.notificationActions"),
            subtitle = chosen.joinToString(", ").ifEmpty { tr("settings.notificationActionsNone") },
            hint = tr("settings.notificationActionsHint"),
            onClick = { menu = true },
        )
        // A zero-width anchor, as tall as the row, at its end edge: the menu opens
        // below the row (or above it, near the screen bottom) flush with its end.
        Box(Modifier.matchParentSize(), contentAlignment = Alignment.TopEnd) {
            Box(Modifier.fillMaxHeight().width(0.dp)) {
                MeronDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    notificationActionIds.forEach { action ->
                        val enabled = action in selected || chosen.size < MAX_NOTIFICATION_ACTIONS
                        DropdownMenuItem(
                            text = { Text(tr(notificationActionLabelKey(action))) },
                            leadingIcon = { Checkbox(checked = action in selected, onCheckedChange = null, enabled = enabled) },
                            enabled = enabled,
                            onClick = { onToggle(action) },
                        )
                    }
                }
            }
        }
    }
}

@Composable
internal fun SettingsSectionLabel(
    text: String,
    hint: String? = null,
    first: Boolean = false,
) {
    var showHint by remember { mutableStateOf(false) }
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier =
            Modifier
                .padding(horizontal = 16.dp)
                .padding(top = if (first) 8.dp else 24.dp, bottom = 8.dp)
                .heightIn(min = 32.dp),
    ) {
        Text(
            text,
            style = MaterialTheme.typography.labelLarge,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        if (hint != null) {
            IconButton(onClick = { showHint = true }, modifier = Modifier.size(32.dp)) {
                Icon(
                    Icons.Filled.Info,
                    contentDescription = hint,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
    if (showHint && hint != null) {
        MeronAlertDialog(
            onDismissRequest = { showHint = false },
            title = { Text(text) },
            text = { Text(hint) },
            confirmButton = { TextButton(onClick = { showHint = false }) { Text(tr("common.close")) } },
        )
    }
}

@Composable
internal fun SettingsEmptyLabel(text: String) {
    Text(
        text,
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
    )
}

@Composable
internal fun SettingsAccountRow(
    account: AccountSummary,
    hidden: Boolean,
    fallbackTitle: String? = null,
    showAccountIdFallback: Boolean = true,
    showDefaultSubtitle: Boolean = true,
    onClick: () -> Unit,
) {
    val label =
        if (showAccountIdFallback) {
            account.displayName.ifBlank { account.email.ifBlank { account.id } }
        } else {
            account.displayName.ifBlank {
                fallbackTitle ?: account.id.takeIf { showAccountIdFallback }.orEmpty()
            }
        }
    SettingsRow(
        icon = if (accountSummaryIsRss(account)) Icons.Filled.RssFeed else Icons.Filled.Inbox,
        leading = {
            AccountBadgeAvatar(
                label = label,
                avatarUrl = account.avatarUrl,
                size = 40.dp,
                fallbackIcon = accountAvatarFallbackIcon(account),
            )
        },
        title = label,
        subtitle =
            listOfNotNull(
                account.email.takeIf { showAccountIdFallback && it.isNotBlank() && it != label },
                if (hidden) tr("settings.account.hiddenFromNavigation") else null,
                if (account.fromSync) tr("sync.account.fromSync") else null,
            ).joinToString(" · ").ifBlank {
                tr("settings.account.accountSettings").takeIf { showDefaultSubtitle }
            },
        onClick = onClick,
    )
}

@Composable
internal fun SettingsRow(
    icon: ImageVector,
    title: String,
    subtitle: String? = null,
    hint: String? = null,
    onClick: () -> Unit,
    leading: (@Composable () -> Unit)? = null,
    trailing: (@Composable () -> Unit)? = null,
    destructive: Boolean = false,
) {
    val accent = if (destructive) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface
    ListItem(
        headlineContent = { SettingsHeadline(title = title, hint = hint, color = accent) },
        supportingContent = subtitle?.let { { Text(it, maxLines = 2, overflow = TextOverflow.Ellipsis) } },
        leadingContent =
            leading ?: {
                Icon(
                    icon,
                    contentDescription = null,
                    tint = if (destructive) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
                )
            },
        trailingContent = trailing,
        modifier = Modifier.heightIn(min = 56.dp).clickable(onClick = onClick),
    )
}

// Full-width text input styled to align with the list rows in the detail forms.
@Composable
internal fun SettingsTextRow(
    value: String,
    label: String,
    onValueChange: (String) -> Unit,
    supporting: String? = null,
    singleLine: Boolean = true,
    minLines: Int = 1,
    keyboardDigits: Boolean = false,
) {
    // Sit the field on a full-width surface strip so the row reads as a white
    // section, matching the ListItem-based rows above and below it.
    Surface(color = MaterialTheme.colorScheme.surface, modifier = Modifier.fillMaxWidth()) {
        OutlinedTextField(
            value = value,
            onValueChange = onValueChange,
            label = { Text(label) },
            supportingText = supporting?.let { { Text(it) } },
            singleLine = singleLine,
            minLines = minLines,
            keyboardOptions =
                if (keyboardDigits) {
                    nativeTextKeyboardOptions.copy(keyboardType = KeyboardType.Number)
                } else {
                    nativeTextKeyboardOptions
                },
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
        )
    }
}

@Composable
internal fun SettingsToggleRow(
    icon: ImageVector,
    title: String,
    subtitle: String? = null,
    hint: String? = null,
    checked: Boolean,
    /** Shown in place of [icon], such as an account's avatar. */
    leading: (@Composable () -> Unit)? = null,
    onToggle: () -> Unit,
) {
    ListItem(
        headlineContent = { SettingsHeadline(title = title, hint = hint) },
        supportingContent = subtitle?.let { { Text(it, maxLines = 2, overflow = TextOverflow.Ellipsis) } },
        leadingContent =
            leading ?: {
                Icon(icon, contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
            },
        trailingContent = {
            Switch(
                checked = checked,
                // The row is the switch, name included, to a screen reader.
                onCheckedChange = null,
                colors = settingsSwitchColors(),
            )
        },
        modifier =
            Modifier
                .heightIn(min = 56.dp)
                .toggleable(value = checked, role = Role.Switch, onValueChange = { onToggle() }),
    )
}

@Composable
internal fun SettingsHeadline(
    title: String,
    hint: String?,
    color: Color = MaterialTheme.colorScheme.onSurface,
) {
    var showHint by remember { mutableStateOf(false) }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(
            title,
            color = color,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f, fill = false),
        )
        if (hint != null) {
            IconButton(onClick = { showHint = true }, modifier = Modifier.size(32.dp)) {
                Icon(
                    Icons.Filled.Info,
                    contentDescription = hint,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
    if (showHint && hint != null) {
        MeronAlertDialog(
            onDismissRequest = { showHint = false },
            title = { Text(title) },
            text = { Text(hint) },
            confirmButton = {
                TextButton(onClick = { showHint = false }) { Text(tr("common.close")) }
            },
        )
    }
}

@Composable
internal fun settingsSwitchColors() = SwitchDefaults.colors()
