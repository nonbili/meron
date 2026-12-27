package jp.nonbili.meron

import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import android.util.Base64
import android.util.Log
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.ComposeFoundationFlags
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Reply
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Archive
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.ErrorOutline
import androidx.compose.material.icons.filled.FilterList
import androidx.compose.material.icons.filled.Inbox
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.MarkEmailUnread
import androidx.compose.material.icons.filled.Menu
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.OpenInFull
import androidx.compose.material.icons.filled.PersonAdd
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.RssFeed
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Star
import androidx.compose.material.icons.filled.StarBorder
import androidx.compose.material.icons.filled.ViewKanban
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material.icons.outlined.Drafts
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.NavigationDrawerItem
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Surface
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.SwipeToDismissBoxValue
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.material3.rememberDrawerState
import androidx.compose.material3.rememberSwipeToDismissBoxState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.FileProvider
import androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen
import androidx.lifecycle.lifecycleScope
import jp.nonbili.meron.shared.AccountAliasParams
import jp.nonbili.meron.shared.AccountAliasesParams
import jp.nonbili.meron.shared.AccountAvatarParams
import jp.nonbili.meron.shared.AccountChatWallpaperParams
import jp.nonbili.meron.shared.AccountFlagParams
import jp.nonbili.meron.shared.AccountIdParams
import jp.nonbili.meron.shared.AccountMediaFileParams
import jp.nonbili.meron.shared.AccountNameParams
import jp.nonbili.meron.shared.AccountReorderParams
import jp.nonbili.meron.shared.AccountRssSyncIntervalParams
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.AddOAuthAccountParams
import jp.nonbili.meron.shared.AddPasswordAccountParams
import jp.nonbili.meron.shared.AddRssAccountParams
import jp.nonbili.meron.shared.AddRssFeedParams
import jp.nonbili.meron.shared.AttachmentReadParams
import jp.nonbili.meron.shared.AutodiscoverAccountParams
import jp.nonbili.meron.shared.ComposeDraft
import jp.nonbili.meron.shared.ContactSuggestParams
import jp.nonbili.meron.shared.ContactSuggestion
import jp.nonbili.meron.shared.CopyThreadParams
import jp.nonbili.meron.shared.DiscardDraftParams
import jp.nonbili.meron.shared.DraftAttachment
import jp.nonbili.meron.shared.ExchangeOAuthCodeParams
import jp.nonbili.meron.shared.ExportOpmlParams
import jp.nonbili.meron.shared.FolderCreateParams
import jp.nonbili.meron.shared.FolderListParams
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.ImportOpmlParams
import jp.nonbili.meron.shared.MarkAllReadParams
import jp.nonbili.meron.shared.MarkReadParams
import jp.nonbili.meron.shared.MarkStarredParams
import jp.nonbili.meron.shared.MessageAttachment
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.MoveRssFeedParams
import jp.nonbili.meron.shared.MoveThreadParams
import jp.nonbili.meron.shared.RemoveRssFeedParams
import jp.nonbili.meron.shared.RssMarkReadParams
import jp.nonbili.meron.shared.RssMarkStarredParams
import jp.nonbili.meron.shared.RssThreadParams
import jp.nonbili.meron.shared.SendIdentity
import jp.nonbili.meron.shared.SharedMobileContract
import jp.nonbili.meron.shared.StarredItemSummary
import jp.nonbili.meron.shared.StorageUsage
import jp.nonbili.meron.shared.SyncMailParams
import jp.nonbili.meron.shared.SyncRssParams
import jp.nonbili.meron.shared.ThreadActionParams
import jp.nonbili.meron.shared.ThreadListParams
import jp.nonbili.meron.shared.ThreadReadParams
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.accountSendIdentities
import jp.nonbili.meron.shared.accountSummaryIsRss
import jp.nonbili.meron.shared.attachmentToDraftAttachment
import jp.nonbili.meron.shared.coreErrorMessage
import jp.nonbili.meron.shared.defaultOAuthRedirectUri
import jp.nonbili.meron.shared.detectReplyFromIdentity
import jp.nonbili.meron.shared.folderIsDrafts
import jp.nonbili.meron.shared.folderIsTrash
import jp.nonbili.meron.shared.formatContactSuggestion
import jp.nonbili.meron.shared.formatSendIdentity
import jp.nonbili.meron.shared.forwardableAttachments
import jp.nonbili.meron.shared.isOAuthCallbackUrl
import jp.nonbili.meron.shared.isPotentialOAuthCallbackUrl
import jp.nonbili.meron.shared.messageEditAsNewDraft
import jp.nonbili.meron.shared.messageForwardDraft
import jp.nonbili.meron.shared.newDraftMessageId
import jp.nonbili.meron.shared.ownAddressList
import jp.nonbili.meron.shared.parseAccountListResponse
import jp.nonbili.meron.shared.parseAttachmentDataResponse
import jp.nonbili.meron.shared.parseAutodiscoverResponse
import jp.nonbili.meron.shared.parseContactSuggestResponse
import jp.nonbili.meron.shared.parseFolderListResponse
import jp.nonbili.meron.shared.parseMailtoUrl
import jp.nonbili.meron.shared.parseMediaFileUrlResponse
import jp.nonbili.meron.shared.parseOAuthCallbackUrlForRedirect
import jp.nonbili.meron.shared.parseOpmlExportResponse
import jp.nonbili.meron.shared.parseOpmlImportCountResponse
import jp.nonbili.meron.shared.parseStarredItemsResponse
import jp.nonbili.meron.shared.parseStorageUsageResponse
import jp.nonbili.meron.shared.parseThreadListPage
import jp.nonbili.meron.shared.parseThreadListResponse
import jp.nonbili.meron.shared.parseThreadReadPage
import jp.nonbili.meron.shared.recipientTail
import jp.nonbili.meron.shared.replaceRecipientTail
import jp.nonbili.meron.shared.threadIdIsRss
import jp.nonbili.meron.shared.toReplyMailParams
import jp.nonbili.meron.shared.toSaveDraftParams
import jp.nonbili.meron.shared.toSendMailParams
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.net.URL
import java.security.MessageDigest
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.UUID
import kotlin.math.abs

class ComposeMainActivity : ComponentActivity() {
    private var incomingMailtoDraft by mutableStateOf<ComposeDraft?>(null)
    private var incomingOAuthCallbackUrl by mutableStateOf<String?>(null)
    private var incomingNotificationThreadTarget by mutableStateOf<jp.nonbili.meron.ui.NotificationThreadTarget?>(null)
    private val foregroundEngineScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val foregroundEngineMutex = Mutex()
    private var foregroundEngineJob: Job? = null

    @Volatile
    private var activityStarted = false

    override fun attachBaseContext(newBase: Context) {
        super.attachBaseContext(localizedAppContext(newBase))
    }

    @OptIn(ExperimentalFoundationApi::class)
    override fun onCreate(savedInstanceState: Bundle?) {
        ComposeFoundationFlags.isNewContextMenuEnabled = true
        installSplashScreen()
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        takeSharedDraft(intent)
        incomingOAuthCallbackUrl = intent.toOAuthCallbackUrl()
        AndroidNotificationService.ensureChannels(this)
        AndroidReminders.refresh(this)
        // The log sink and crash handler are installed process-wide in
        // MeronApplication, before any component (including background sync)
        // starts, so nothing to install here.
        if (!MeronCoreNative.isLoaded()) {
            AndroidSyncDiagnosticLog.append(this, "Rust core failed to load: ${describeCoreLoadFailure(this)}")
        }
        AndroidBackgroundSyncScheduler.sync(this, loadAppBoolean(this, BACKGROUND_SYNC_ENABLED_PREF, true))
        jp.nonbili.meron.ui.androidImageContext = this
        val dbKey =
            if (MeronCoreNative.isLoaded()) {
                runCatching { MeronDbKey.get(this) }
                    .onFailure { AndroidSyncDiagnosticLog.append(this, "store key not stored: ${it.javaClass.simpleName}") }
                    .getOrNull()
            } else {
                null
            }
        val coreInitJson = dbKey?.let { MeronCoreNative.configureJson(filesDir.absolutePath, it) }.orEmpty()
        val storeTrouble =
            when {
                !MeronCoreNative.isLoaded() -> {
                    jp.nonbili.meron.ui.StoreTrouble
                        .EngineMissing(describeCoreLoadFailure(this))
                }

                dbKey == null -> {
                    jp.nonbili.meron.ui.StoreTrouble.KeyNotStored
                }

                MeronDbKey.unreadable -> {
                    jp.nonbili.meron.ui.StoreTrouble.KeyUnreadable
                }

                else -> {
                    null
                }
            }
        // The open profile: the local one, or a server the device signed in
        // to, whose commands go there. Each keeps its own app state.
        // A notification opens the profile its mail is in. Only a fresh
        // start: opening again on another profile keeps the same intent.
        // Android restores a killed app with the intent it was first started
        // with, a Move request already answered included.
        if (savedInstanceState != null && !savedInstanceState.getBoolean(STATE_MOVE_PENDING)) {
            intent.removeExtra(AndroidNotificationService.EXTRA_MOVE)
        }
        if (savedInstanceState == null) intent.notificationProfileId(this)?.let { switchToNotificationProfile(it) }
        val serverTransport = HttpServerTransport()
        val profileHost = AndroidProfileHost(this, serverTransport)
        val server = ServerProfiles.active(this)
        val profileId = server?.first?.id ?: jp.nonbili.meron.ui.LOCAL_PROFILE_ID
        openProfileId = profileId
        // Only a notification of the profile opened: another's account,
        // folder and thread mean nothing here.
        incomingNotificationThreadTarget = intent.notificationTargetIn(this, profileId)
        val appPrefs =
            jp.nonbili.meron.ui
                .AndroidAppPreferences(this, ServerProfiles.prefsName("meron_app", profileId))
        val kanbanPrefs =
            jp.nonbili.meron.ui
                .AndroidAppPreferences(this, ServerProfiles.prefsName("meron_kanban", profileId))
        val localeController =
            jp.nonbili.meron.ui
                .AndroidLocaleController(this)
        val platformServices = AndroidPlatformServices(this)
        val mobileHost = AndroidMobileHost(this, profileId)
        setContent {
            val appCore =
                remember {
                    if (server != null) {
                        val (profile, token) = server
                        LoggedMeronCore(
                            ServerProfileCore(
                                applicationContext,
                                jp.nonbili.meron.shared.RemoteMeronCore(
                                    profile.url,
                                    token,
                                    serverTransport,
                                    showsReminders = { AndroidReminders.canShow(applicationContext) },
                                ) {
                                    profileHost.signedOutOfServer(profile.id, token)
                                },
                                profile.id,
                            ),
                        )
                    } else {
                        JniMeronCore { AndroidNotificationService.requestReconcile(applicationContext) }
                    }
                }
            val coreLoaded = server != null || MeronCoreNative.isLoaded()
            androidx.compose.runtime.CompositionLocalProvider(jp.nonbili.meron.ui.LocalProfileHost provides profileHost) {
                jp.nonbili.meron.ui.StoreTroubleGate(
                    // A server keeps its own store.
                    trouble = storeTrouble.takeIf { server == null },
                    prefs = appPrefs,
                    locale = localeController,
                    onRetry = { recreate() },
                    onErase = { MeronDbKey.eraseAndStartOver(applicationContext) },
                ) {
                    jp.nonbili.meron.ui.NewerStoreGate(
                        core = appCore,
                        // A server keeps its own store.
                        coreLoaded = server == null && MeronCoreNative.isLoaded(),
                        prefs = appPrefs,
                        locale = localeController,
                        onQuit = { finishAndRemoveTask() },
                    ) {
                        jp.nonbili.meron.ui.MeronApp(
                            core = appCore,
                            coreLoaded = coreLoaded,
                            prefs = appPrefs,
                            kanbanPrefs = kanbanPrefs,
                            services = platformServices,
                            locale = localeController,
                            mobileHost = mobileHost,
                            coreInitJson = if (server == null) coreInitJson else "",
                            incomingMailtoDraft = incomingMailtoDraft,
                            onMailtoDraftConsumed = ::consumeMailtoIntent,
                            incomingOAuthCallbackUrl = incomingOAuthCallbackUrl,
                            onOAuthCallbackConsumed = ::consumeOAuthIntent,
                            incomingNotificationThreadTarget = incomingNotificationThreadTarget,
                            onNotificationThreadTargetConsumed = ::consumeMoveRequest,
                            // Storing and pushing to the OS both happen in MeronApp; the
                            // Activity only has to reload its resources for the new language.
                            onLanguageApplied = { recreate() },
                        )
                    }
                }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        takeSharedDraft(intent)
        incomingOAuthCallbackUrl = intent.toOAuthCallbackUrl()
        incomingNotificationThreadTarget = intent.notificationTargetIn(this, openProfileId)
        intent.notificationProfileId(this)?.let { id ->
            // Opening again on it delivers the target, in onCreate.
            if (id != openProfileId && switchToNotificationProfile(id)) recreate()
        }
    }

    /** The profile the app opens on: [id], a notification's. False when
     *  that's gone, which leaves the open one. */
    private fun switchToNotificationProfile(id: String): Boolean {
        if (id != jp.nonbili.meron.ui.LOCAL_PROFILE_ID && ServerProfiles.signedIn(this, id) == null) return false
        if (ServerProfiles.activeId(this) != id) ServerProfiles.setActive(this, id)
        return true
    }

    private var openProfileId = jp.nonbili.meron.ui.LOCAL_PROFILE_ID

    private var sharedDraftJob: Job? = null

    /** Opens a mailto link's draft, or once its files are read, what was shared. */
    private fun takeSharedDraft(intent: Intent) {
        sharedDraftJob?.cancel()
        incomingMailtoDraft = intent.toMailtoDraft()
        if (incomingMailtoDraft != null || !intent.sharesContent) return
        sharedDraftJob =
            lifecycleScope.launch {
                val shared = withContext(Dispatchers.IO) { intent.toSharedComposeDraft(applicationContext) }
                incomingMailtoDraft = shared.draft
                if (shared.tooLarge.isNotEmpty()) {
                    val message =
                        generatedIcuString(
                            resourceLanguageTag(),
                            "mobile.share.tooLarge",
                            mapOf("name" to shared.tooLarge.joinToString(", "), "size" to MAX_SHARED_BYTES / 1024 / 1024),
                        )
                    Toast.makeText(this@ComposeMainActivity, message, Toast.LENGTH_LONG).show()
                }
            }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putBoolean(STATE_MOVE_PENDING, intent.getBooleanExtra(AndroidNotificationService.EXTRA_MOVE, false))
    }

    /** Pressing a button leaves its row in the shade, unlike tapping the row, so
     *  Move clears it here. The request also comes off the intent: recreating
     *  the activity would otherwise ask again. */
    private fun consumeMoveRequest() {
        if (!intent.getBooleanExtra(AndroidNotificationService.EXTRA_MOVE, false)) return
        val accountName = intent.getStringExtra(AndroidNotificationService.EXTRA_MOVE_ACCOUNT_NAME).orEmpty()
        val accountId = intent.getStringExtra(AndroidNotificationService.EXTRA_ACCOUNT_ID).orEmpty()
        val folder = intent.getStringExtra(AndroidNotificationService.EXTRA_FOLDER).orEmpty()
        val threadKey = intent.getStringExtra(AndroidNotificationService.EXTRA_THREAD_KEY).orEmpty()
        setIntent(
            Intent(intent).apply {
                removeExtra(AndroidNotificationService.EXTRA_MOVE)
                removeExtra(AndroidNotificationService.EXTRA_MOVE_ACCOUNT_NAME)
            },
        )
        val cleared = AndroidNotificationService.cancelThreadRows(this, accountId, threadKey, openProfileId)
        if (cleared.isEmpty()) return
        AndroidNotificationService.refreshNewMailSummary(this, accountId, accountName, folder, cleared, openProfileId)
    }

    private fun consumeMailtoIntent() {
        incomingMailtoDraft = null
        setIntent(
            Intent(intent).apply {
                action = Intent.ACTION_MAIN
                data = null
                clipData = null
                removeExtra(Intent.EXTRA_EMAIL)
                removeExtra(Intent.EXTRA_CC)
                removeExtra(Intent.EXTRA_BCC)
                removeExtra(Intent.EXTRA_SUBJECT)
                removeExtra(Intent.EXTRA_TEXT)
                removeExtra(Intent.EXTRA_STREAM)
            },
        )
    }

    private fun consumeOAuthIntent() {
        incomingOAuthCallbackUrl = null
        setIntent(
            Intent(intent).apply {
                action = Intent.ACTION_MAIN
                data = null
                clipData = null
            },
        )
    }

    @Deprecated("Deprecated in ComponentActivity; fine for a single fire-and-forget permission request")
    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<String>,
        grantResults: IntArray,
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == NOTIFICATION_PERMISSION_REQUEST_CODE) {
            AndroidReminders.refresh(this)
            ServerPush.syncIfPermissionChanged(this)
            jp.nonbili.meron.ui.NotificationPermissionSignal
                .signal()
        }
    }

    // Host the shared Engine (warm session pool + foreground IMAP IDLE) only while
    // the activity is visible; park it (stop IDLE, drop pooled sockets) when it
    // isn't. Off the main thread since foreground opens the DB and spawns IDLE.
    override fun onStart() {
        super.onStart()
        AndroidScheduledMail.refresh(this)
        // System settings may have changed permission or muted the channel.
        AndroidReminders.refresh(this)
        // Each return: a server down at the last, or whose pushes changed,
        // is asked again. Retries in the background can't always reach it,
        // as Android cuts a cached app off the network.
        ServerPush.sync(this)
        activityStarted = true
        // The background worker syncs while the activity is stopped, and its
        // core events never reach this composition. Announce the return so the
        // visible mailbox re-reads the store instead of showing what was on
        // screen when the user left.
        jp.nonbili.meron.ui.AppForegroundSignal
            .signal()
        foregroundEngineJob?.cancel()
        foregroundEngineJob =
            foregroundEngineScope.launch {
                refreshForegroundManagedTokens()
                if (!isActive || !activityStarted) return@launch
                foregroundEngineMutex.withLock {
                    if (!isActive || !activityStarted) return@withLock
                    invokeEngineLifecycle("engine.foreground")
                }
                // AccountManager access tokens are short-lived. Keep the stored
                // token fresh while this activity remains visible so a later
                // IDLE reconnect does not authenticate with an expired token.
                while (isActive && activityStarted) {
                    delay(FOREGROUND_TOKEN_REFRESH_CHECK_INTERVAL_MS)
                    refreshForegroundManagedTokens()
                }
            }
    }

    override fun onResume() {
        super.onResume()
        AndroidNotificationService.resumedProfileId = openProfileId
    }

    override fun onPause() {
        if (AndroidNotificationService.resumedProfileId == openProfileId) AndroidNotificationService.resumedProfileId = null
        super.onPause()
    }

    override fun onStop() {
        activityStarted = false
        foregroundEngineJob?.cancel()
        foregroundEngineJob = null
        super.onStop()
        // Mail read or archived in the app changes the count the home screen
        // is about to show.
        AndroidUnreadWidget.refreshAsync(this)
        foregroundEngineScope.launch {
            foregroundEngineMutex.withLock {
                // A newer onStart may have won while this stop was queued.
                if (!activityStarted) invokeEngineLifecycle("engine.background")
            }
        }
    }

    /** Refresh Android AccountManager-owned Gmail tokens before any foreground
     *  watcher authenticates. Browser-flow OAuth is refreshed inside Engine. */
    private suspend fun refreshForegroundManagedTokens() {
        if (!MeronCoreNative.isLoaded()) return
        val response =
            runCatching { MeronCoreNative.invokeJson("""{"id":91,"method":"account.list"}""") }
                .getOrElse { error ->
                    logForegroundEngineError("account list failed before foreground watch: ${error.message}")
                    return
                }
        coreErrorMessage(response)?.let { message ->
            logForegroundEngineError("account list failed before foreground watch: $message")
            return
        }
        parseAccountListResponse(response)
            .filterNot { account -> accountSummaryIsRss(account) || account.paused || account.needsReconnect }
            .forEach { account ->
                val refresh =
                    runCatching {
                        GoogleAccountManagerAuth.mintAndPushToken(
                            this,
                            account.id,
                            requestId = 91L,
                            skipIfFresh = true,
                        )
                    }.getOrElse { error ->
                        logForegroundEngineError("token refresh crashed before foreground watch for ${account.id}: ${error.message}")
                        return@forEach
                    }
                when (refresh) {
                    GoogleAccountManagerAuth.TokenRefresh.Failed -> {
                        logForegroundEngineError("token refresh failed before foreground watch for ${account.id}")
                    }

                    GoogleAccountManagerAuth.TokenRefresh.TransientError -> {
                        logForegroundEngineError("token refresh hit a network error before foreground watch for ${account.id}")
                    }

                    GoogleAccountManagerAuth.TokenRefresh.NotNeeded,
                    GoogleAccountManagerAuth.TokenRefresh.StillFresh,
                    is GoogleAccountManagerAuth.TokenRefresh.Refreshed,
                    -> {
                        Unit
                    }
                }
            }
    }

    private fun invokeEngineLifecycle(method: String) {
        if (!MeronCoreNative.isLoaded()) {
            logForegroundEngineError("$method skipped because the Rust core is unavailable")
            return
        }
        val response =
            runCatching {
                MeronCoreNative.invokeJson("{\"id\":92,\"method\":\"$method\",\"params\":{}}")
            }.getOrElse { error ->
                logForegroundEngineError("$method crashed: ${error.message}")
                return
            }
        coreErrorMessage(response)?.let { message ->
            logForegroundEngineError("$method failed: $message")
        }
        // onStop can race a final non-cancellable JNI foreground call. If that
        // happened, park the engine once more so no activity-owned watch leaks.
        if (method == "engine.foreground" && !activityStarted) {
            invokeEngineLifecycle("engine.background")
        }
    }

    private fun logForegroundEngineError(message: String) {
        Log.e(FOREGROUND_ENGINE_TAG, message)
        AndroidSyncDiagnosticLog.appendRedacted(this, "$FOREGROUND_ENGINE_TAG: $message")
    }

    fun currentMailtoDraftForTesting(): ComposeDraft? = incomingMailtoDraft

    fun currentOAuthCallbackUrlForTesting(): String? = incomingOAuthCallbackUrl

    private companion object {
        const val STATE_MOVE_PENDING = "move_pending"
        const val FOREGROUND_ENGINE_TAG = "MeronForegroundEngine"
        const val FOREGROUND_TOKEN_REFRESH_CHECK_INTERVAL_MS = 5 * 60 * 1_000L
    }
}

/** The profile of the mail a notification opens: a server's, or (named or
 *  not) the local one. Null for an intent opening no mail, and for one
 *  whose profile was since signed in again as someone else. */
private fun Intent.notificationProfileId(context: Context): String? {
    if (toNotificationThreadTarget() == null) return null
    val id = getStringExtra(AndroidNotificationService.EXTRA_PROFILE_ID) ?: return jp.nonbili.meron.ui.LOCAL_PROFILE_ID
    val identity = getStringExtra(AndroidNotificationService.EXTRA_PROFILE_IDENTITY).orEmpty()
    return id.takeIf { ServerProfiles.identity(context, id) == identity }
}

/** The mail a notification opens, if it is in [profileId]. */
private fun Intent.notificationTargetIn(
    context: Context,
    profileId: String,
): jp.nonbili.meron.ui.NotificationThreadTarget? = toNotificationThreadTarget()?.takeIf { notificationProfileId(context) == profileId }

private fun Intent.toNotificationThreadTarget(): jp.nonbili.meron.ui.NotificationThreadTarget? {
    AndroidChatNotifications.targetOf(this)?.let { (account, chat) ->
        return jp.nonbili.meron.ui
            .NotificationThreadTarget(accountId = account, folder = "", chatId = chat)
    }
    val account = getStringExtra(AndroidNotificationService.EXTRA_ACCOUNT_ID).orEmpty()
    val folder = getStringExtra(AndroidNotificationService.EXTRA_FOLDER).orEmpty()
    val threadKey = getStringExtra(AndroidNotificationService.EXTRA_THREAD_KEY).orEmpty()
    // The group summary carries no thread key: it opens the folder, not a thread.
    if (account.isBlank() || folder.isBlank()) return null
    return jp.nonbili.meron.ui
        .NotificationThreadTarget(
            accountId = account,
            folder = folder,
            threadKey = threadKey,
            move = getBooleanExtra(AndroidNotificationService.EXTRA_MOVE, false),
        )
}
