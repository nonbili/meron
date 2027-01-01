package jp.nonbili.meron.ui

import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.AddedDefaults
import jp.nonbili.meron.shared.CalendarItem
import jp.nonbili.meron.shared.ChangelogRelease
import jp.nonbili.meron.shared.ContactSuggestion
import jp.nonbili.meron.shared.DraftAttachment
import jp.nonbili.meron.shared.FORWARD_QUOTE_MARKER
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.MeronCore
import jp.nonbili.meron.shared.MessageAttachment
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.ProxySpec
import jp.nonbili.meron.shared.QuickReplySignature
import jp.nonbili.meron.shared.QuietRange
import jp.nonbili.meron.shared.SignatureTracking
import jp.nonbili.meron.shared.StarredItemSummary
import jp.nonbili.meron.shared.StorageUsage
import jp.nonbili.meron.shared.TaskListSummary
import jp.nonbili.meron.shared.TaskSummary
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.coercePollIntervalMinutes
import jp.nonbili.meron.shared.defaultOAuthRedirectUri
import jp.nonbili.meron.shared.protocol.ComposeDefaults
import jp.nonbili.meron.shared.protocol.DraftForwards
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlin.uuid.ExperimentalUuidApi
import kotlin.uuid.Uuid

internal data class ComposeSeed(
    // Recipients as parsed entries rather than raw text: the chips field
    // rewrites "a@b" to "a@b, " the moment it first renders, and that is the
    // field tidying itself, not the user adding anyone.
    val to: List<String> = emptyList(),
    val cc: List<String> = emptyList(),
    val bcc: List<String> = emptyList(),
    val replyTo: String = "",
    val subject: String = "",
    val attachments: List<DraftAttachment> = emptyList(),
)

internal data class ComposeDraftOwner(
    val accountId: String,
    val draftId: String,
    // The thread this draft replies in, blank for a standalone compose. A draft
    // is not always present in the loaded messages, so this is what says which
    // thread's draft marker the discard clears.
    val threadId: String = "",
)

private val topScreens = setOf(Screen.Mail, Screen.Kanban, Screen.Tasks, Screen.Calendar, Screen.Contacts, Screen.Chats)

@OptIn(ExperimentalUuidApi::class)
internal class MeronMobileState(
    val scope: CoroutineScope,
    val core: MeronCore,
    val coreLoaded: Boolean,
    val prefs: AppPreferences,
    val kanbanPrefs: AppPreferences,
    val services: PlatformServices,
    val locale: LocaleController,
    val mobileHost: MobileHost,
    /** Write-through/hydrate bridge between the platform caches above and the
     *  authoritative `settings` table. See MobileSettings.kt. */
    val settingsMirror: SettingsMirror,
) {
    init {
        migrateLegacyMailFolder(prefs)
    }

    val snackbarHost = SnackbarHostState()
    val deviceSync = DeviceSyncState(core)

    /** Null where there is no microphone. */
    val voiceNotes =
        services.voiceRecorder?.let { recorder ->
            VoiceNotes(recorder) { problem ->
                status =
                    trs(
                        when (problem) {
                            VoiceNoteProblem.Refused -> "composer.voiceNote.denied"
                            VoiceNoteProblem.Failed -> "composer.voiceNote.failed"
                        },
                    )
            }
        }
    val chats = ChatsState(core, scope, text = { key, args -> trs(key, args) }, say = { scope.launch { snackbarHost.showSnackbar(it) } }, sounds = services.soundPlayer?.let { SoundPlayback(it, scope) { voiceNotes?.recording == true } })

    val people = PeopleState(core, scope, signIn = { signInForPerson(it) })

    /** The service picked to sign in to for chats, or empty. */
    var chatSignInService by mutableStateOf("")

    /** Whether that is for an account already here, so not to be picked anew. */
    var chatSigningInAgain by mutableStateOf(false)
    var syncedSettingsRevision by mutableStateOf(0)

    /** A server's settings reload waits for its turn: news of more writes
     *  meanwhile is taken up by it. */
    var serverSettingsReloadQueued = false
    var syncedRulesRevision by mutableStateOf(0)
    var syncedEncryptionRevision by mutableStateOf(0)
    var recentThreadTransfers by mutableStateOf(loadRecentThreadTransfers(prefs))

    /** Error for actions that need the native core when it failed to load;
     *  includes the host's load diagnostics (ABIs, missing split APK, ...) so a
     *  screenshot of the message is enough to diagnose the install. */
    val coreUnavailableMessage: String
        get() {
            val detail = mobileHost.coreLoadDiagnostics.trim()
            return if (detail.isEmpty()) "Rust core not packaged." else "Rust core not packaged. $detail"
        }

    // Wired by the composable after its platform pickers/launchers are created.
    var launchOpmlExport: (String) -> Unit = {}
    var launchBackupExport: (String) -> Unit = {}
    var launchAttachmentSave: (String) -> Unit = {}
    var launchGoogleAccountPicker: () -> Unit = {}

    var host by mutableStateOf("")

    // Set once the field holds a server the user owns (typed by hand, or
    // pre-filled from the account being reconnected), so autodiscovery knows
    // not to replace it. A host it filled in itself stays replaceable.
    var hostTouched by mutableStateOf(false)
    var email by mutableStateOf("")
    var username by mutableStateOf("")
    var password by mutableStateOf("")
    var displayName by mutableStateOf("")
    var senderName by mutableStateOf("")
    var imapPort by mutableStateOf("993")
    var imapPortTouched by mutableStateOf(false)
    var imapSecurity by mutableStateOf(MailSecurity.TLS)
    var imapSecurityTouched by mutableStateOf(false)
    var smtpHost by mutableStateOf("")
    var usernameTouched = false
    var smtpHostTouched by mutableStateOf(false)
    var smtpPort by mutableStateOf("465")
    var smtpPortTouched by mutableStateOf(false)
    var smtpSecurity by mutableStateOf(MailSecurity.TLS)
    var smtpSecurityTouched by mutableStateOf(false)
    var passwordServerSettingsOpen by mutableStateOf(false)

    // Last email we ran autodiscovery for, so the automatic (on-blur) lookup
    // doesn't repeat for an unchanged address.
    var lastAutodiscoverEmail by mutableStateOf("")
    var passwordAutodiscoverGeneration = 0

    // Set to a managed account id when its on-device Google token can no longer
    // be silently refreshed, signalling the user must reconnect it.
    var googleReauthAccountId by mutableStateOf<String?>(null)
    var oauthProvider by mutableStateOf("gmail")
    var oauthEmail by mutableStateOf("")
    var oauthAccessToken by mutableStateOf("")
    var oauthRefreshToken by mutableStateOf("")
    var oauthExpiresAt by mutableStateOf("0")
    var oauthRedirectUri by mutableStateOf(defaultOAuthRedirectUri())
    var oauthState by mutableStateOf(Uuid.random().toString())
    var oauthVerifier by mutableStateOf(Uuid.random().toString() + Uuid.random().toString())
    var oauthAuthorizationCode by mutableStateOf("")
    var rssFeedUrl by mutableStateOf("")
    var rssDisplayName by mutableStateOf("")
    var accountJson by mutableStateOf("")
    var coreAccounts by mutableStateOf(emptyList<AccountSummary>())

    /** The start screen picked in Settings; null for the last used one. */
    var startupTarget by mutableStateOf(loadStartupTarget(prefs))
    var showStartupTargetDialog by mutableStateOf(false)
    private val startupMailbox = startupTarget?.takeIf { it.boardId.isBlank() }
    var selectedCoreAccountId by mutableStateOf(startupMailbox?.accountId ?: loadLastMailAccountId(prefs))
    internal val folderReadGuard = FolderReadGuard()
    internal val threadRemovalGuard = ThreadRemovalGuard()
    var coreFolders by mutableStateOf(emptyList<FolderSummary>())
    var foldersByAccount by mutableStateOf(emptyMap<String, List<FolderSummary>>())
    var selectedCoreFolder by mutableStateOf(startupMailbox?.folderId ?: loadLastMailFolder(prefs))

    /** Parent folders the folder pickers show closed (see [folderCollapseKey]). */
    var collapsedFolders by mutableStateOf(loadAppStringSet(prefs, COLLAPSED_FOLDERS_PREF))
    var mailSearch by mutableStateOf("")
    var mailSearchScope by mutableStateOf(loadMailSearchScope(prefs))
    var mailFilter by mutableStateOf(FilterMode.All)

    /** Keep only threads with attachments; combines with [mailFilter]. */
    var mailAttachmentsOnly by mutableStateOf(false)
    var coreThreads by mutableStateOf(emptyList<ThreadSummary>())
    var mailboxCache by mutableStateOf(emptyMap<MailboxCacheKey, MailboxLoadResult>())

    // Identifies the query whose results are currently in coreThreads. This is
    // deliberately separate from mailSearch, which changes while the user is
    // still editing an unsubmitted query.
    var visibleMailboxKey by mutableStateOf<MailboxCacheKey?>(null)
    var activeMailboxLoadKey by mutableStateOf<MailboxCacheKey?>(null)
    var activeInitialMailboxKey: MailboxCacheKey? = null
    var syncingUnfetchedMailbox by mutableStateOf(false)
    var initialMailboxSyncFailed by mutableStateOf<MailboxCacheKey?>(null)
    val initialMailboxSyncs = mutableMapOf<MailboxCacheKey, Deferred<AccountSyncException?>>()

    /** A reload that stepped aside for the load already out for its mailbox,
     *  null when none. That load read the store before whatever prompted the
     *  reload changed it — a post-send draft discard, say — so its rows are not
     *  the answer the reload was after; it runs again once that load settles. */
    var deferredMailboxReload: DeferredMailboxReload? = null

    // The quiet fetch of the accounts the visible list does not cover
    // (see syncOtherAccountsInBackground).
    var otherAccountsSyncing = false
    var otherAccountsSyncedAtMillis = 0L
    var activeMailboxLoadToken by mutableStateOf(0L)

    /** Bumped when a folder rename changes an account's folder names, so a
     *  mailbox read begun before it does not cache the old names. */
    var mailboxFolderGeneration = 0L
    var activeMailboxLoadStartedAtMillis by mutableStateOf(0L)
    var blockingMailboxLoadWarned by mutableStateOf(false)

    // True once a blocking inbox load has outlived the soft timeout with the
    // sync still in flight — switches the loader to "still syncing" copy
    // instead of surfacing a timeout error for a slow-but-healthy first sync.
    var blockingMailboxLoadSlow by mutableStateOf(false)
    var selectedMailThreadIds by mutableStateOf(emptySet<String>())

    // The kanban column the selection was made in: like desktop, a selection
    // stays within one column.
    var kanbanSelectionColumnKey by mutableStateOf<String?>(null)
    var selectedMailMoveThreads by mutableStateOf(emptyList<ThreadSummary>())

    // Counts mail list swipes, so a Move's folder load opens the picker only if
    // nothing was swiped since.
    var swipeMoveRequest = 0
    var selectedTagThread by mutableStateOf<ThreadSummary?>(null)
    var showTagsDialog by mutableStateOf(false)

    // Set while the "empty trash/junk" confirmation is on screen; the delete only
    // runs if the user confirms.
    var pendingEmptyFolder by mutableStateOf<EmptyFolderTarget?>(null)
    var pendingDeleteFolder by mutableStateOf<DeleteFolderTarget?>(null)
    var selectedMailCopyThreads by mutableStateOf(emptyList<ThreadSummary>())

    // False until the first inbox load (cache or server) settles, so the list can
    // show a loading indicator instead of an empty state on cold start.
    var initialThreadsLoaded by mutableStateOf(false)
    var initialAccountsLoaded by mutableStateOf(false)

    /** The core is upgrading its store, which holds up every other command. */
    var coreMigrating by mutableStateOf(false)
    var mailboxCursor by mutableStateOf("")
    var mailboxAccountCursors by mutableStateOf(emptyMap<String, String>())

    // Per-account header depth the visible mailbox holds: one page until the user
    // pages further. Reloads re-request it so a background sync event can't shrink
    // the list under a scrolled reader.
    var mailboxPageDepth by mutableStateOf(MAILBOX_PAGE_SIZE)

    // In-flight debounce for event-driven mailbox reloads.
    var mailboxReloadJob: Job? = null

    // A server sign-in asking for its provider's address: another tap waits.
    var serverSignInJob: Job? = null
    var mailListScrollToTopRequest by mutableStateOf(0L)
    var loadingMoreThreads by mutableStateOf(false)
    var selectedCoreThread by mutableStateOf<ThreadSummary?>(null)

    // Null when the conversation was opened from outside a list (a task, a
    // card's action sheet), which leaves nothing to swipe through.
    var threadBrowseSource by mutableStateOf<ThreadBrowseSource?>(null)

    // The conversations either side of the open one, by thread id, and the
    // reads for them still out.
    var threadPreviews by mutableStateOf(emptyMap<String, ThreadPreview>())
    val threadPreviewReads = mutableSetOf<String>()
    var activeThreadReadToken by mutableStateOf(0L)

    // Refreshes of the open conversation, numbered as they start, and the
    // newest one to have written. A refresh writes page by page, so it must
    // stop once a later one has put fresher pages on screen — but not before:
    // a later refresh that fails writes nothing.
    var threadRefreshGeneration = 0L
    var threadRefreshApplied = 0L

    // HTML or plain text chosen from a conversation's menu, by thread id, for
    // the session; other conversations follow their account's setting.
    var conversationHtmlOverrides by mutableStateOf(emptyMap<String, Boolean>())
    var previousTopScreen by mutableStateOf(Screen.Mail)

    /** The board or smart folder the open chat was opened from, which leaving it
     *  goes back to; null for the list of chats. */
    var chatOpenedFrom by mutableStateOf<Screen?>(null)
    var composeReturnScreen by mutableStateOf(Screen.Mail)

    // Custom views, in the core `settings` row desktop shares. Read with the
    // accounts; an edit re-reads the row inside the lock, as it is one list.
    var customViews by mutableStateOf(emptyList<CustomView>())
    var customViewsLoaded = false
    var customViewsGeneration = 0
    val customViewsWrites = Mutex()
    var customViewEditor by mutableStateOf<CustomViewEditor?>(null)
    var customViewSaving by mutableStateOf(false)
    var customViewError by mutableStateOf("")
    var pendingDeleteView by mutableStateOf<CustomView?>(null)

    // Parse saved boards as-is here; the default board (seeded with the user's
    // accounts) is created later in applyAccounts once accounts are available, so a
    // fresh install gets per-account columns without re-seeding on every restart.
    var kanbanBoards by mutableStateOf(parseKanbanBoards(kanbanPrefs.getString(KANBAN_BOARDS_PREF, "")))

    // Null when the start screen is no board, or one that has been deleted.
    private val startupBoardId = startupTarget?.boardId?.takeIf { id -> kanbanBoards.any { it.id == id } }
    var activeKanbanBoardId by mutableStateOf(startupBoardId ?: loadActiveKanbanBoardId(kanbanPrefs))
    var kanbanColumns by mutableStateOf(emptyMap<String, KanbanColumnState>())

    /** Newest `loadKanbanColumn` request per column key. Two reloads of one
     *  column can be out at once — the Sent copy event's and a post-discard
     *  one — and only the newest may write: the earlier read the store before
     *  the change the later is reacting to, and landing last it would put the
     *  stale card back. */
    val kanbanColumnLoadTokens = mutableMapOf<String, Long>()
    var kanbanFilter by mutableStateOf(loadKanbanFilter(kanbanPrefs))
    var kanbanAttachmentsOnly by mutableStateOf(loadKanbanAttachmentsOnly(kanbanPrefs))
    var kanbanSearch by mutableStateOf(loadKanbanSearch(kanbanPrefs))
    var kanbanSearchScope by mutableStateOf(loadKanbanSearchScope(kanbanPrefs))
    var kanbanSearchFolderScope by mutableStateOf(loadKanbanSearchFolderScope(kanbanPrefs))
    var kanbanSettingsTargetId by mutableStateOf<String?>(null)
    var kanbanMenuOpen by mutableStateOf(false)
    var kanbanMarkingRead by mutableStateOf(false)
    var showKanbanColumnDialog by mutableStateOf(false)
    var pendingNewFolder by mutableStateOf<NewFolderTarget?>(null)

    /** The [pendingNewFolder] whose folder the server is making. */
    var creatingNewFolder by mutableStateOf<NewFolderTarget?>(null)
    var pendingRenameFolder by mutableStateOf<RenameFolderTarget?>(null)

    /** The name typed into the new-folder or rename dialog. */
    var folderNameInput by mutableStateOf("")

    /** Why the folder [pendingNewFolder] asked for was not made, until it is
     *  tried again. Shown in the dialog, which covers the status message. */
    var newFolderError by mutableStateOf("")
    var to by mutableStateOf("")
    var composeFromAccountId by mutableStateOf("")
    var composeFromEmail by mutableStateOf("")
    var composeDraftId by mutableStateOf("")
    var composeDraftSaved by mutableStateOf(false)

    // Account the draft was last saved under. Discards must target this
    // account: the user can switch the From identity to another account after
    // an autosave, and discarding under the new account would orphan the copy
    // on the old one.
    var composeDraftAccountId by mutableStateOf("")
    var composeDraftCleanupOwners = emptyList<ComposeDraftOwner>()

    // True while a send round-trip is running; gates re-entry (a second Send
    // tap must not submit the message twice) and pauses draft autosaves so a
    // save landing mid-send can't resurrect the just-discarded draft.
    var composeSendInFlight by mutableStateOf(false)

    // Owns all asynchronous work started for one full-composer session. Opening
    // another compose invalidates completions from the previous one.
    var composeSessionGeneration = 0
    var composeIdentityGeneration = 0
    var composeSignaturePending by mutableStateOf(false)
    val composeSaveMutex = Mutex()

    // Serializes read-state writes on mail — scroll-driven marks and the
    // reader's own toggles — so they reach the server in the order they were
    // made (a whole-thread mark queued behind a per-message one cannot overtake
    // a newer "mark unread"), and a per-message mark's rollback lands before a
    // whole-thread mark launched after it settles.
    val readMarkMutex = Mutex()

    // What the open conversation's messages show while those writes overlap.
    val readLedger = MessageReadLedger()

    var composeInReplyTo by mutableStateOf("")
    var composeEncrypt by mutableStateOf<Boolean?>(null)

    /** The composer's OpenPGP sign switch for mail that isn't encrypted; null: the account's default. */
    var composeSign by mutableStateOf<Boolean?>(null)
    var composeCryptoLocked by mutableStateOf(false)

    /** The composer answers an encrypted message: switching encryption off asks
     *  first and leaves its quote out. */
    var composeReplyEncrypted by mutableStateOf(false)
    var incompleteRecipientQuestion by mutableStateOf<Pair<String, CompletableDeferred<Boolean>>?>(null)
    var cryptoKeyChangeQuestion by mutableStateOf<Pair<String, CompletableDeferred<Boolean>>?>(null)
    var composeReferences by mutableStateOf("")

    /** The message the composer forwards, marked as forwarded once this is sent. */
    var composeForwards by mutableStateOf<DraftForwards?>(null)

    /** The account a recovered mail was written from, gone since: it is saved
     *  on no server until the user chooses another. */
    var composeLostAccountId = ""

    // The quoted original of a forward or a quoted reply, as HTML, plus the
    // inline images it references. The composer itself edits plain text; these
    // ride alongside so the send path can rebuild the HTML alternative. Both are
    // empty for every other kind of draft, which stays plain-text-only.
    var composeForwardHtml by mutableStateOf("")
    var composeForwardInlineAttachments by mutableStateOf(emptyList<DraftAttachment>())

    // Where the quote starts in the plain body: the forward header, or a quoted
    // reply's attribution line (see forwardHtmlForSend).
    var composeQuoteMarker by mutableStateOf(FORWARD_QUOTE_MARKER)

    // The quote a reply was opened with, as the plain body holds it. While it is
    // still there untouched it is no more the user's writing than the seeded
    // signature is (see composeIsBlank).
    var composeReplyQuote by mutableStateOf("")

    // The message a reply answers, quoted but folded away: it goes out under the
    // body until the user unfolds it into the body or removes it.
    var composeFoldedQuote by mutableStateOf<ReplyQuote?>(null)
    var locallyDraftedThreadIds by mutableStateOf(emptySet<String>())
    var locallyDiscardedThreadIds by mutableStateOf(emptySet<String>())
    var subject by mutableStateOf("")
    var body by mutableStateOf("")
    var quickReplyBody by mutableStateOf("")

    // Moves focus into the reply bar, with the caret where it says ("Quote in reply").
    var quickReplyFocusRequest by mutableStateOf(QuickReplyFocusRequest(0, 0))
    var quickReplyAttachments by mutableStateOf(emptyList<DraftAttachment>())

    /** While the bar's reply moves to the full editor, which saves it from then on. */
    var quickReplyHandingOver = false
    var quickReplyFailure by mutableStateOf("")
    var quickReplyDraftId by mutableStateOf("")
    var quickReplyDraftSaved by mutableStateOf(false)
    var quickReplyInReplyTo by mutableStateOf("")
    var quickReplyReferences by mutableStateOf("")
    var quickReplyThreadId by mutableStateOf("")
    var quickReplySendThreadId by mutableStateOf("")
    var quickReplyAutosaveDeferred = false

    // Send-as address explicitly chosen in the reply bar's From row. Blank means
    // "auto" — fall back to the alias the original was delivered to
    // (detectReplyFromIdentity). Cleared on thread switch, so an override never
    // leaks into the next conversation.
    var quickReplyFrom by mutableStateOf("")

    // Where the reply bar's signature stands. The box holds only what the user
    // writes: the signature is added on save and send (quickReplyOutgoingText).
    // Which one needs no tracking, unlike [composeSignature]: the bar's From row
    // only offers aliases of the one account, and those share a signature.
    var quickReplySignature by mutableStateOf(QuickReplySignature.On)

    // The quote the draft loaded into the bar ended in, which the signature goes
    // above while the box still ends in it.
    var quickReplyQuote = ""

    // The message the user chose to answer (swiped, or its menu's Reply), quoted
    // whatever the setting says. Null answers the conversation: see quickReplyAnswered.
    var quickReplyTarget by mutableStateOf<MessageBody?>(null)

    // The box as the draft's text was put in it, to tell what has been written since.
    var quickReplyLoadedText = ""

    // The attachments of the draft in the bar, while they are being read back;
    // it gives null when they can't be.
    var quickReplyAttachmentsLoad by mutableStateOf<Deferred<List<DraftAttachment>?>?>(null)

    // Same double-send/autosave-race gate as composeSendInFlight, for the
    // inline reply bar.
    var quickReplySendInFlight by mutableStateOf(false)
    var quickReplyGeneration = 0
    val quickReplySaveMutex = Mutex()

    // Debounce bookkeeping for autosaving the quick-reply draft as the user
    // types; not UI state, so a plain var rather than mutableStateOf.
    var quickReplyAutosaveJob: Job? = null

    // Server drafts a quick reply has consumed by sending, held while that send
    // settles. The copy on the server outlives the send until its discard
    // returns, and reopening the conversation in that window would otherwise
    // hydrate the just-sent text straight back into the reply bar. Normalized
    // draft ids; dropped once the discard succeeds — a failed one is retried
    // (see retrySentDraftDiscard) and its stale copy stays held meanwhile. Not
    // UI state, so a plain set rather than mutableStateOf.
    val quickReplyConsumedDraftIds = mutableSetOf<String>()

    /** Gaps between further attempts at discarding a sent message's draft after
     * the one following the send failed. */
    internal var sentDraftDiscardRetryDelaysMs = listOf(5_000L, 30_000L, 120_000L, 600_000L)

    /** Thread id and draft id an autosave landed for a send that was waiting on
     * the save lock, where the reply bar had already moved on and could not
     * carry the id across. Consumed by that send when it takes the lock. */
    var quickReplySendDraftHandover: Pair<String, String>? = null
    private var statusMessage by mutableStateOf("")
    internal var statusIsError by mutableStateOf(false)
        private set
    var status: String
        get() = statusMessage
        set(value) {
            statusIsError = false
            statusMessage = value
        }

    /** [completed] of [total] is the progress of a bulk transfer that failed partway. */
    internal fun showTransferFailure(
        key: String,
        error: Throwable,
        completed: Int = 0,
        total: Int = 0,
    ) {
        Log.w("Mail", "Mail transfer failed", error)
        val message = mailTransferError(error, trs(key)) { template, fields -> trs(template, fields) }
        status =
            if (completed > 0) {
                "$message ${trs("mail.transferError.bulkProgress", mapOf("completed" to completed, "total" to total))}"
            } else {
                message
            }
        statusIsError = true
    }

    var syncing by mutableStateOf(false)
    var showUnreadBadges by mutableStateOf(loadAppBoolean(prefs, SHOW_UNREAD_BADGES_PREF, true))
    var showUnifiedInboxNav by mutableStateOf(loadAppBoolean(prefs, SHOW_UNIFIED_INBOX_PREF, true))
    var tasksEnabled by mutableStateOf(loadAppBoolean(prefs, TASKS_ENABLED_PREF, false))
    var calendarEnabled by mutableStateOf(loadAppBoolean(prefs, CALENDAR_ENABLED_PREF, false))
    var calendarWeekNumbers by mutableStateOf(loadAppBoolean(prefs, CALENDAR_WEEK_NUMBERS_PREF, false))

    /** The calendar screen's month (1-12) and what is in it; empty until opened. */
    var calendarYear by mutableStateOf(localDateParts(currentTimeMillis()).year)
    var calendarMonth by mutableStateOf(localDateParts(currentTimeMillis()).month)
    var calendarItems by mutableStateOf(emptyList<CalendarItem>())

    /** CalDAV (and Google Calendar) accounts, for the Calendars & tasks page. */
    var calendarAccounts by mutableStateOf(emptyList<DavAccount>())

    /** Synced calendars shown, for colours, the filter and the editor's picker. */
    var syncedCalendars by mutableStateOf(emptyList<SyncedCalendar>())

    /** The project's links and color presets, from the core. */
    var appConstants by mutableStateOf(AppConstants())

    /** Calendars left out of the views ([LOCAL_CALENDAR] for this device's
     *  events). Only what is drawn: hidden events stay synced and alert. */
    var hiddenCalendars by mutableStateOf(loadAppStringSet(prefs, HIDDEN_CALENDARS_PREF))

    /** The calendar the last new event went in, offered first for the next. */
    var lastCalendar by mutableStateOf(prefs.getString(LAST_CALENDAR_PREF, ""))

    /** A sync asked for from the calendar is running. */
    var calendarSyncing by mutableStateOf(false)

    /** An account just added, whose card opens to show its calendars. */
    var newCalendarAccountId by mutableStateOf("")
    var googleTasksAccounts by mutableStateOf(emptyList<GoogleTasksAccount>())

    /** A Google Calendar, Contacts or Tasks sign-in under way, and why the
     *  last one failed (empty when it did not). */
    var googleSignIn by mutableStateOf<GoogleServiceSignIn?>(null)
    var googleSignInError by mutableStateOf("")

    /** Bumped by each Google service sign-in and by Cancel, so a late answer
     *  to an older one is ignored. */
    internal var googleSignInAttempt = 0

    /** Bumped when address books change outside the Contacts screen (a
     *  Google Contacts sign-in finishing), so it re-reads them. */
    var addressBooksVersion by mutableStateOf(0)

    /** Lists and items for the Tasks screen; empty until it is first opened. */
    var taskLists by mutableStateOf(emptyList<TaskListSummary>())
    var pendingTaskThread by mutableStateOf<ThreadSummary?>(null)

    /** The open task [pendingTaskThread] already has, to move or make due. */
    internal var pendingTask by mutableStateOf<TaskSummary?>(null)

    /** A thread is being filed in Tasks; a second tap meanwhile is dropped. */
    internal var filingMailToTasks = false

    /** The open conversation's task, which its Tasks button toggles: its open
     *  task, else the one finished last; null when it has none. Kept with the
     *  thread it was read for, so a page beside the open one never shows it. */
    var threadTask by mutableStateOf<ThreadTask?>(null)

    /** The conversation whose task was just completed from its button, which
     *  shows a tick for a moment; null when none is. */
    var threadTaskFlash by mutableStateOf<String?>(null)
    internal var threadTaskFlashJob: Job? = null
    internal var threadTaskReads = 0
    var activeTaskListId by mutableStateOf("")
    var tasks by mutableStateOf(emptyList<TaskSummary>())
    var tasksLoading by mutableStateOf(false)

    /** The snackbar for the latest task change, replaced by the next one
     *  rather than queued behind it. */
    internal var taskNotice: Job? = null

    /** Counts task changes that may end in a notice; see startTaskChange. */
    internal var taskChanges = 0

    /** A task the Tasks screen should open for editing once its list is on
     *  screen: the one tapped in the calendar. */
    var pendingTaskEditId by mutableStateOf("")
    var showSenderImages by mutableStateOf(loadAppBoolean(prefs, SHOW_SENDER_IMAGES_PREF, false))
    var showThreadAvatars by mutableStateOf(loadAppBoolean(prefs, SHOW_THREAD_AVATARS_PREF, true))
    var threadPreviewLine by mutableStateOf(loadAppBoolean(prefs, THREAD_PREVIEW_LINE_PREF, false))
    var darkMailBodies by mutableStateOf(loadAppBoolean(prefs, DARK_MAIL_BODIES_PREF, false))
    var autoFitMessages by mutableStateOf(loadAppBoolean(prefs, AUTO_FIT_MESSAGES_PREF, false))
    var scrollLongHtmlMessages by mutableStateOf(loadAppBoolean(prefs, SCROLL_LONG_HTML_MESSAGES_PREF, false))
    var chatFullMessages by mutableStateOf(loadAppBoolean(prefs, CHAT_FULL_MESSAGES_PREF, false))
    var chatScrollLongMessages by mutableStateOf(loadAppBoolean(prefs, CHAT_SCROLL_LONG_MESSAGES_PREF, false))
    var pullToClose by mutableStateOf(loadAppBoolean(prefs, PULL_TO_CLOSE_PREF, true))
    var quoteReplies by mutableStateOf(loadAppBoolean(prefs, QUOTE_REPLIES_PREF, false))
    var suggestContactsFrom by mutableStateOf(prefs.getString(SUGGEST_CONTACTS_FROM_PREF, "everyone"))
    var suggestDeviceContacts by mutableStateOf(loadAppBoolean(prefs, SUGGEST_DEVICE_CONTACTS_PREF, false))

    /** The user just refused access to them, which only the system settings may undo. */
    var deviceContactsRefused by mutableStateOf(false)
    var liveMailPushEnabled by mutableStateOf(loadAppBoolean(prefs, LIVE_MAIL_PUSH_PREF, false))
    var chatPushAsked by mutableStateOf(loadAppBoolean(prefs, CHAT_PUSH_ASKED_PREF, false))
    var backgroundSyncEnabled by mutableStateOf(loadAppBoolean(prefs, BACKGROUND_SYNC_ENABLED_PREF, true))
    var notificationActions by mutableStateOf(loadNotificationActions(prefs))
    var pollIntervalMinutes by mutableStateOf(
        coercePollIntervalMinutes(loadAppInt(prefs, POLL_INTERVAL_MINUTES_PREF, 15)),
    )
    var sendShortcutMode by mutableStateOf(loadSendShortcutMode(prefs))
    var markAsReadAfter by mutableStateOf(loadMarkAsReadAfter(prefs))
    var mailTranslationEngine by mutableStateOf(loadMailTranslationEngine(prefs))
    var conversationLayout by mutableStateOf(loadConversationLayout(prefs))
    var conversationFooter by mutableStateOf(loadConversationFooter(prefs))
    var swipeStartToEndAction by mutableStateOf(loadSwipeAction(prefs, SWIPE_START_TO_END_PREF))
    var swipeEndToStartAction by mutableStateOf(loadSwipeAction(prefs, SWIPE_END_TO_START_PREF))
    var swipeMessageToReply by mutableStateOf(loadAppBoolean(prefs, SWIPE_MESSAGE_TO_REPLY_PREF, false))
    var conversationToolbar by mutableStateOf(loadConversationToolbar(prefs))
    var appFontScale by mutableStateOf(loadAppFontScale(prefs))
    var messageFontScale by mutableStateOf(loadMessageFontScale(prefs))
    var kanbanColumnWidth by mutableStateOf(
        loadAppInt(prefs, KANBAN_COLUMN_WIDTH_PREF, KANBAN_COLUMN_DEFAULT_WIDTH)
            .coerceIn(KANBAN_COLUMN_MIN_WIDTH, KANBAN_COLUMN_MAX_WIDTH),
    )
    var hiddenNavigationAccountIds by mutableStateOf(loadAppStringSet(prefs, HIDDEN_NAV_ACCOUNTS_PREF))
    private var messagesState by mutableStateOf(emptyList<MessageBody>())

    // Whatever installs the open conversation's messages — a reload from the
    // core, another action restoring its snapshot — they show the read state of
    // writes still in flight (see readLedger), which the core does not have yet.
    var messages: List<MessageBody>
        get() = messagesState
        set(value) {
            messagesState = readLedger.overlay(value, { it.id }, { it.unread }) { message, unread -> message.copy(unread = unread) }
        }

    /** The user's reactions made here, by message id: shown at once, and until
     *  a reload brings their Sent copy. See [reactToMessage]. */
    var ownReactions by mutableStateOf(emptyMap<String, List<String>>())

    /** The message every emoji is offered for (see [MailEmojiPicker]). */
    var emojiPickerMessage by mutableStateOf<MessageBody?>(null)

    /** The emoji last picked there, latest first. */
    var recentReactions by mutableStateOf(loadRecentReactions(prefs))
    var messageCursor by mutableStateOf("")
    var loadingMoreMessages by mutableStateOf(false)
    var attachments by mutableStateOf(emptyList<DraftAttachment>())
    var cc by mutableStateOf("")
    var bcc by mutableStateOf("")
    var replyTo by mutableStateOf("")

    /** What of the draft's Reply-To, Cc and Bcc its account put there; null for
     *  one opened as it was saved. */
    var composeAddedDefaults: AddedDefaults? = null
    var recipientSuggestionField by mutableStateOf("")
    var recipientSuggestions by mutableStateOf(emptyList<ContactSuggestion>())
    var recipientSuggestionJob: Job? = null
    var recipientSuggestionGeneration = 0

    // Restore the last top-level screen on cold start, unless Settings names a
    // start screen; persist whenever the user navigates to a top-level screen so
    // a restart returns to the same place.
    private var screenState by
        mutableStateOf(
            when {
                startupBoardId != null -> Screen.Kanban
                startupMailbox != null -> Screen.Mail
                else -> loadLastTopScreen(prefs)
            },
        )
    var screen: Screen
        get() = screenState
        set(value) {
            screenState = value
            startupUnsettled = false
            if (value in topScreens) {
                saveLastTopScreen(prefs, value)
            }
        }

    /** The start screen from Settings is showing, but the accounts that tell
     *  whether it still exists are not in, and nothing else was opened since. */
    private var startupUnsettled = startupBoardId != null || startupMailbox != null

    /** Once the accounts are in: remember the start screen as the last used one,
     *  or go to that when the mailbox is gone from this device. */
    internal fun settleStartupTarget() {
        if (!startupUnsettled) return
        if (startupBoardId != null) saveActiveKanbanBoardId(kanbanPrefs, startupBoardId)
        val opened = startupBoardId != null || mailSelectionExists(selectedCoreAccountId)
        screen = if (opened) screenState else loadLastTopScreen(prefs)
    }

    var errorBanner by mutableStateOf<String?>(null)
    var syncError by mutableStateOf<MobileSyncError?>(null)

    // The certificate a server presented that we could not validate, once the
    // user has asked to see it. Non-null puts the trust dialog on screen.
    var certPrompt by mutableStateOf<MobileCertPrompt?>(null)
    var certPromptBusy by mutableStateOf(false)

    // The exact operation refused by a certificate. A prompt snapshots this so
    // unrelated failures cannot change what accepting that prompt resumes.
    var pendingCertificateRetry: PendingCertificateRetry? = null

    // The message a refused send was carrying, kept so the retry sends exactly
    // that one rather than whatever the composer holds by then.
    var pendingComposeSend: PendingComposeSend? = null
    var pendingQuickReplySend: PendingQuickReplySend? = null
    var addSection by mutableStateOf(AddAccountSection.Mail)
    var notificationPermissionGranted by mutableStateOf(mobileHost.notificationsEnabled())
    var notificationBannerDismissed by mutableStateOf(loadAppBoolean(prefs, NOTIFICATION_BANNER_DISMISSED_PREF, false))
    var accountsLoading by mutableStateOf(false)
    var mailboxMenuOpen by mutableStateOf(false)
    var mailSelectionMenuOpen by mutableStateOf(false)
    var accountSettingsTargetId by mutableStateOf<String?>(null)
    var accountSettingsProxyTargetId by mutableStateOf<String?>(null)
    var settingsGeneralTarget by mutableStateOf(false)

    /** Whether the settings are to open at the chat accounts. */
    var chatAccountsSettingsTarget by mutableStateOf(false)
    var showAddFeedDialog by mutableStateOf(false)
    var addFeedUrl by mutableStateOf("")
    var addFeedError by mutableStateOf("")
    var addFeedSubmitting by mutableStateOf(false)
    var rssAccountAdding by mutableStateOf(false)
    var showAboutDialog by mutableStateOf(false)
    var showScheduledMail by mutableStateOf(false)
    var scheduledMailRevision by mutableStateOf(0)

    // Whether the open profile's core keeps mail to send later.
    var sendLaterOffered by mutableStateOf(false)

    /** Whether people can be invited to events: an older Meron server can't. */
    var guestsOffered by mutableStateOf(false)

    // Whether the open profile's server keeps chats.
    var serverChatsOffered by mutableStateOf(false)

    // Whether mailboxes are on that server's own mail servers only.
    var mailServersFixed by mutableStateOf(false)

    // The queue, read again on each scheduled.changed: the drawer shows its row
    // only while this holds something, and the Scheduled screen lists it.
    var scheduledMessages by mutableStateOf<List<jp.nonbili.meron.shared.ScheduledMessage>?>(null)
    var scheduledLoadError by mutableStateOf<String?>(null)
    var showChangelogDialog by mutableStateOf(false)

    // Summary of a crash from the previous run, read once at startup; blank
    // when the last run ended cleanly. Clearing it hides the report prompt.
    var pendingCrashReport by mutableStateOf(mobileHost.pendingCrashReport())
    var pendingOpmlExport by mutableStateOf("")

    // Backup / restore (see MeronMobileState+Backup.kt). The export document
    // waits here for the save-file picker; the restore document waits here only
    // when the file turned out to be encrypted, so the retry after the
    // passphrase prompt doesn't send the user back to the file picker.
    var pendingBackupExport by mutableStateOf("")
    var pendingBackupMissingSecret by mutableStateOf(emptyList<String>())
    var pendingBackupRestore by mutableStateOf("")
    var backupPassphraseMode by mutableStateOf<BackupPassphraseMode?>(null)
    var backupPassphraseError by mutableStateOf("")
    var backupBusy by mutableStateOf(false)
    var backupRestoreGeneration = 0
    var accountLoadGeneration = 0
    var proxyLoadGeneration = 0
    var accountMediaUploadTarget by mutableStateOf<AccountMediaUploadTarget?>(null)
    var kanbanBoardMediaTarget by mutableStateOf<KanbanBoardMediaTarget?>(null)

    // App-wide proxy. Unlike the other preferences it lives in the core store,
    // not platform prefs: the socket layer reads it, including from background
    // syncs that never build this state.
    var appProxy by mutableStateOf(ProxySpec.off)

    // App-wide signature HTML, in the same core `settings` row desktop writes,
    // so a restored backup carries it across platforms. Accounts can override it
    // (see AccountSummary.signature).
    var appSignatureHtml by mutableStateOf("")

    // Senders whose remote content always loads, whatever an account's own
    // "load remote images" toggle says. Lives in the same core `settings` row
    // desktop writes, and the core applies it when it bakes a message body —
    // this copy is what the reader shows and edits.
    var remoteImageSenders by mutableStateOf<List<String>>(emptyList())

    // Bumped by each allowlist read *and* by each write that lands, so neither a
    // slow earlier read nor the startup read can answer over a fresher value —
    // a reload (a backup restore) or an edit made while the read was in flight.
    var remoteImageSendersLoadGeneration = 0

    // The allowlist is stored as one whole-list row, so two edits racing would
    // each write a list the other's change is missing from. Every write takes
    // this first and re-reads the row inside it, making the pair one step.
    val remoteImageSendersWrites = Mutex()

    // Default event alerts (timed minutes and all-day days, or NO_ALERT), from
    // the core `settings` rows desktop shares.
    var reminderLeadMinutes by mutableStateOf(DEFAULT_ALERT_MINUTES)
    var reminderAllDayDays by mutableStateOf(DEFAULT_ALL_DAY_ALERT_DAYS)
    var reminderLeadLoadGeneration = 0

    // The calendar new events start in ([DEFAULT_CALENDAR_SETTING_KEY]).
    var defaultCalendar by mutableStateOf("")

    // The synced calendar accepted invitations go in, or empty for this
    // device; the core `settings` row desktop shares. Read with the alerts.
    var inviteCalendar by mutableStateOf("")
    var autoAddInvites by mutableStateOf(false)

    // Whether this device's own calendar is used, likewise.
    var localCalendarEnabled by mutableStateOf(true)

    // Whether the core looks for one-time codes in mail, from the core
    // `settings` row desktop shares. Off until the user switches it on.
    var detectOneTimeCodes by mutableStateOf(false)
    var detectOneTimeCodesLoadGeneration = 0

    // Two quick toggles must reach the core in the order they were made, or
    // the stored choice could end up the earlier one: each save takes this.
    val detectOneTimeCodesWrites = Mutex()

    // The daily ranges new mail stays silent in, each switched on or off on
    // its own, from the core `settings` row (this device only); the core marks
    // arrivals inside an enabled range quiet.
    var quietHours by mutableStateOf(emptyList<QuietRange>())
    var quietHoursLoadGeneration = 0

    // Until the stored ranges are read, an edit would build on the empty
    // default and overwrite them, so the editor stays hidden.
    var quietHoursLoaded by mutableStateOf(false)
    val quietHoursWrites = Mutex()

    // `app.prefsSet` applies writes in arrival order, so two quick picks must
    // reach the core in the order they were made: each save takes this first.
    val alertDefaultWrites = Mutex()

    // Likewise for the calendar invitations are filed in.
    val defaultCalendarWrites = Mutex()
    val inviteCalendarWrites = Mutex()
    val autoAddInvitesWrites = Mutex()
    val localCalendarWrites = Mutex()

    // And for an account's default addresses. What the core last accepted is
    // kept per account while later edits are still being saved.
    val composeDefaultsWrites = Mutex()
    var composeDefaultsGeneration = 0
    val savedComposeDefaults = mutableMapOf<String, ComposeDefaults?>()

    // What the compose body knows about the signature in it, so changing the From
    // identity can swap it for the new account's. Null means unmanaged — a body
    // this app did not compose (see SignatureTracking).
    var composeSignature by mutableStateOf<SignatureTracking>(null)

    // The recipients, subject and attachments the composer was opened with. A
    // reply arrives with To and Subject already filled in, and a forward with the
    // message attached, so "did the user write anything" is measured against this
    // rather than against empty fields.
    var composeSeed by mutableStateOf(ComposeSeed())

    val unsentMail = UnsentMailStore()

    // The key the open composer is kept under, once it has been.
    var composeUnsentKey = ""

    // What the server was last given of the composer and of the reply bar.
    var composeSavedMail: UnsentMail? = null

    // A mail put back without its files: not saved as a draft until the user
    // edits it or leaves.
    var composeIncompleteMail: UnsentMail? = null
    var quickReplySavedMail: UnsentMail? = null

    /** The files the draft in the bar came with. */
    var quickReplyLoadedAttachments: List<DraftAttachment> = emptyList()

    /** The bar's reply is kept on the device, or was: emptying the bar drops it. */
    var quickReplyUnsentKept = false

    // Whether the app-wide signature row has been read back from the core.
    // A compose opened before it lands (a cold-start `mailto:` link) would
    // otherwise record "this account has no signature" and never revisit it.
    var appSignatureLoaded by mutableStateOf(false)

    // Bumped by each app-signature read, so a slow earlier one cannot answer
    // after a reload (a backup restore) has asked for a fresher value.
    var appSignatureLoadGeneration = 0
    var appSignatureLoadCompletion = CompletableDeferred<Unit>()
    var storageUsage by mutableStateOf<StorageUsage?>(null)
    var storageBusy by mutableStateOf(false)

    // In-app changelog: null while loading/unloaded, populated on success.
    var changelog by mutableStateOf<List<ChangelogRelease>?>(null)
    var changelogLoading by mutableStateOf(false)
    var changelogError by mutableStateOf(false)
    var storageClearConfirming by mutableStateOf(false)
    var imagePreview by mutableStateOf<ImagePreview?>(null)
    var pendingAttachmentSave by mutableStateOf<MessageAttachment?>(null)

    // "Show original": the message whose source is open, null when closed.
    var messageSourceView by mutableStateOf<MessageSourceView?>(null)
}
