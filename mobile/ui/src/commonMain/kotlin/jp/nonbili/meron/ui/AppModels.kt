package jp.nonbili.meron.ui

import androidx.compose.ui.graphics.ImageBitmap
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.ThreadReadPage
import jp.nonbili.meron.shared.ThreadSummary

internal enum class Screen { Mail, Kanban, Tasks, Calendar, Contacts, Chats, Person, Thread, Compose, AddAccount, Settings }

internal object AppRoutes {
    const val Mail = "mail"
    const val Kanban = "kanban"
    const val Tasks = "tasks"
    const val Calendar = "calendar"
    const val Contacts = "contacts"
    const val Chats = "chats"
    const val Person = "person"
    const val Compose = "compose"
    const val AddAccount = "add-account"
    const val Settings = "settings"
}

// Thread has no route of its own: a conversation is drawn over the route it
// was opened from (see MeronMobileScreenContent).
internal fun Screen.route(): String =
    when (this) {
        Screen.Mail -> AppRoutes.Mail
        Screen.Kanban -> AppRoutes.Kanban
        Screen.Tasks -> AppRoutes.Tasks
        Screen.Calendar -> AppRoutes.Calendar
        Screen.Contacts -> AppRoutes.Contacts
        Screen.Chats -> AppRoutes.Chats
        Screen.Person -> AppRoutes.Person
        Screen.Thread -> AppRoutes.Mail
        Screen.Compose -> AppRoutes.Compose
        Screen.AddAccount -> AppRoutes.AddAccount
        Screen.Settings -> AppRoutes.Settings
    }

internal fun appRouteToScreen(route: String?): Screen? =
    when (route?.substringBefore("?")) {
        AppRoutes.Mail -> Screen.Mail
        AppRoutes.Kanban -> Screen.Kanban
        AppRoutes.Tasks -> Screen.Tasks
        AppRoutes.Calendar -> Screen.Calendar
        AppRoutes.Contacts -> Screen.Contacts
        AppRoutes.Chats -> Screen.Chats
        AppRoutes.Person -> Screen.Person
        AppRoutes.Compose -> Screen.Compose
        AppRoutes.AddAccount -> Screen.AddAccount
        AppRoutes.Settings -> Screen.Settings
        else -> null
    }

internal data class AccountMediaUploadTarget(
    val account: AccountSummary,
    val wallpaper: Boolean,
)

internal data class KanbanBoardMediaTarget(
    val board: KanbanBoardSpec,
    val wallpaper: Boolean,
)

/**
 * One message's remote-content state, as the conversation resolves it: the
 * account's "load remote images" toggle, the app-wide sender allowlist, and any
 * reveal the reader has made while the thread is open (see [RemoteContentPolicy]).
 */
internal data class MessageRemoteContent(
    /** Whether this message's remote content may load right now. */
    val allowRemote: Boolean,
    /** Bare sender address, or empty when sender management is unavailable. */
    val senderAddress: String = "",
    val senderAllowed: Boolean = false,
    /** Show this message's remote content, for as long as the thread is open. */
    val onReveal: () -> Unit = {},
    /** Add [senderAddress] to the app-wide allowlist. */
    val onAllowSender: () -> Unit = {},
)

/** A decoded image ready to preview, share, or save. Carries raw bytes so the
 *  share/save platform services can write the original file. */
internal data class ImagePreview(
    val title: String,
    val image: ImageBitmap,
    val bytes: ByteArray,
    val mimeType: String,
    val fileName: String,
) {
    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is ImagePreview) return false
        return title == other.title &&
            mimeType == other.mimeType &&
            fileName == other.fileName &&
            bytes.contentEquals(other.bytes)
    }

    override fun hashCode(): Int {
        var result = title.hashCode()
        result = 31 * result + mimeType.hashCode()
        result = 31 * result + fileName.hashCode()
        result = 31 * result + bytes.contentHashCode()
        return result
    }
}

/** Where a tapped notification lands. A blank [threadKey] — what a group
 *  summary carries — opens the folder without selecting a thread. */
data class NotificationThreadTarget(
    val accountId: String,
    val folder: String,
    val threadKey: String = "",
    /** The chat to open on a chat account, instead of any mail. */
    val chatId: Long = 0,
    /** Ask where to move the conversation once it is open. */
    val move: Boolean = false,
    val nonce: Long = currentTimeMillis(),
)

internal enum class FilterMode { All, Unread, Starred }

/** Which folders a search spans: only the viewed folder, or all folders in the account. */
internal enum class SearchScope { Folder, All }

internal fun SearchScope.protocolValue(): String =
    when (this) {
        SearchScope.Folder -> "folder"
        SearchScope.All -> "all"
    }

internal fun parseSearchScope(
    raw: String?,
    default: SearchScope,
): SearchScope =
    when (raw) {
        "folder" -> SearchScope.Folder
        "all" -> SearchScope.All
        else -> default
    }

internal enum class SendShortcutMode { Enter, ModEnter }

/**
 * How a thread's messages are laid out.
 * [Chat]: left/right chat bubbles, every message expanded.
 * [Traditional]: full-width stacked messages, collapsed to a one-line summary
 * except the newest and the unread ones (the classic mail-client reading view).
 */
internal enum class ConversationLayout { Chat, Traditional }

/** What sits at the bottom of a conversation: the quick-reply bar, a bar of
 *  reply/forward/delete buttons, or nothing. */
internal enum class ConversationFooter { Reply, Actions, None }

/** How a chat bubble shows a long body: folded to its first lines, scrolling
 *  inside the bubble, or in full. Stored as two settings, so versions that
 *  know only "full messages" still honor it. */
internal enum class LongMessages { Fold, Scroll, Full }

internal fun longMessages(
    full: Boolean,
    scroll: Boolean,
): LongMessages =
    when {
        full -> LongMessages.Full
        scroll -> LongMessages.Scroll
        else -> LongMessages.Fold
    }

/** What swiping a row of the mail list one way does. */
internal enum class SwipeAction { Archive, Move, Delete, None }

internal const val UNIFIED_ACCOUNT_ID = "unified"
internal const val INBOX_FOLDER = "inbox"
internal const val STARRED_FOLDER = "starred"
internal const val KANBAN_PREFS = "kanban"
internal const val KANBAN_BOARDS_PREF = "kanban_boards_v1"
internal const val ACTIVE_KANBAN_BOARD_PREF = "active_kanban_board_id_v1"
internal const val KANBAN_FILTER_PREF = "kanban_filter_v1"
internal const val KANBAN_ATTACHMENTS_PREF = "kanban_attachments_only_v1"
internal const val KANBAN_SEARCH_PREF = "kanban_search_v1"
internal const val KANBAN_SEARCH_SCOPE_PREF = "kanban_search_scope_v1"
internal const val KANBAN_SEARCH_FOLDER_SCOPE_PREF = "kanban_search_folder_scope_v1"
internal const val APP_PREFS = "meron_app_prefs"
internal const val MAIL_SEARCH_SCOPE_PREF = "mail_search_scope_v1"
internal const val APPEARANCE_MODE_PREF = "appearance_mode_v1"
internal const val THEME_FOLLOW_SYSTEM_PREF = "theme_follow_system_v1"
internal const val LIGHT_THEME_PREF = "light_theme_v1"
internal const val DARK_THEME_PREF = "dark_theme_v1"
internal const val CUSTOM_THEMES_PREF = "custom_themes_v1"
internal const val SHOW_UNREAD_BADGES_PREF = "show_unread_badges_v1"
internal const val SHOW_UNIFIED_INBOX_PREF = "show_unified_inbox_v1"

/** Whether the optional Tasks screen is offered. Off until the user asks for it. */
internal const val TASKS_ENABLED_PREF = "tasks_enabled_v1"

/** Whether the optional Calendar screen is offered, like Tasks. */
internal const val CALENDAR_ENABLED_PREF = "calendar_enabled_v1"
internal const val CALENDAR_WEEK_NUMBERS_PREF = "calendar_week_numbers_v1"
internal const val HIDDEN_CALENDARS_PREF = "hidden_calendars_v1"
internal const val LAST_CALENDAR_PREF = "last_calendar_v1"
internal const val SHOW_SENDER_IMAGES_PREF = "show_sender_images_v1"

/** Whether thread rows show the sender avatar; off gives denser rows. */
internal const val SHOW_THREAD_AVATARS_PREF = "show_thread_avatars_v1"

/** Whether thread rows put the preview on a line of its own, under the subject
 *  (sender, subject, preview), instead of after the subject. Off by default. */
internal const val THREAD_PREVIEW_LINE_PREF = "thread_preview_line_v1"

/** Whether HTML mail bodies are darkened under a dark theme. Off by default:
 *  the sender's own colors are what the mail was designed in. */
internal const val DARK_MAIL_BODIES_PREF = "dark_mail_bodies_v1"

/** Whether conversation bubbles shrink over-wide HTML mail to fit, the way the
 *  full-screen reader always does. Off by default. */
internal const val AUTO_FIT_MESSAGES_PREF = "auto_fit_messages_v1"
internal const val SCROLL_LONG_HTML_MESSAGES_PREF = "scroll_long_html_messages_v1"

/** Whether chat bubbles grow to fit long bodies instead of scrolling inside a
 *  capped box, so only the conversation scrolls. Off by default. */
internal const val CHAT_FULL_MESSAGES_PREF = "chat_full_messages_v1"
internal const val CHAT_SCROLL_LONG_MESSAGES_PREF = "chat_scroll_long_messages_v1"

/** Whether a drag past either end of a conversation or the message reader,
 *  or down from the reader's top bar, pulls the view to close it. On by
 *  default; off, a drag only ever scrolls the content. The key predates the
 *  top edge joining in, when it covered only the drag up past the bottom. */
internal const val PULL_TO_CLOSE_PREF = "pull_up_to_close_v1"

/** What sits at the bottom of a conversation (see [ConversationFooter]). */
internal const val CONVERSATION_FOOTER_PREF = "conversation_footer_v1"

/** What swiping a mail list row from its start, or from its end, does (see
 *  [SwipeAction]). By reading direction, as the row's own gestures are, so a
 *  right-to-left layout keeps the gestures it had before they were settable. */
internal const val SWIPE_START_TO_END_PREF = "swipe_start_to_end_v1"
internal const val SWIPE_END_TO_START_PREF = "swipe_end_to_start_v1"

/** Whether swiping a message left, in a conversation, answers it instead of
 *  moving to the next conversation. */
internal const val SWIPE_MESSAGE_TO_REPLY_PREF = "swipe_message_to_reply_v1"

/** Which actions sit on a conversation's top bar, in order (see ConversationToolbarUi.kt). */
internal const val CONVERSATION_TOOLBAR_PREF = "conversation_toolbar_v1"

/** Whether replies carry the message they answer, quoted under the reply text.
 *  Off by default: replies read as chat messages. */
internal const val QUOTE_REPLIES_PREF = "quote_replies_v1"

// Which addresses from mail recipient autocomplete offers: everyone, written, none.
internal const val SUGGEST_CONTACTS_FROM_PREF = "suggest_contacts_from_v1"

// Whether recipient autocomplete also searches the device's own contacts.
internal const val SUGGEST_DEVICE_CONTACTS_PREF = "suggest_device_contacts_v1"
internal const val NOTIFICATION_BANNER_DISMISSED_PREF = "notification_banner_dismissed_v1"
internal const val LIVE_MAIL_PUSH_PREF = "live_mail_push_v1"

/** Whether the user was asked if chats should stay connected. */
internal const val CHAT_PUSH_ASKED_PREF = "chat_push_asked_v1"
internal const val BACKGROUND_SYNC_ENABLED_PREF = "background_sync_enabled_v1"

/** Which buttons a new-mail notification carries, as a set of the ids below.
 *  Read by the Android notification service straight from the platform store
 *  (same key and ids in AppUiUtils.kt), since it posts while the UI is not
 *  running. Unset means the default three; Move is opt-in. */
internal const val NOTIFICATION_ACTIONS_PREF = "notification_actions_v1"
internal const val NOTIFICATION_ACTION_ARCHIVE = "archive"
internal const val NOTIFICATION_ACTION_MARK_READ = "mark_read"
internal const val NOTIFICATION_ACTION_MOVE = "move"
internal const val NOTIFICATION_ACTION_DELETE = "delete"

/** Android shows no more buttons than this on one notification. */
internal const val MAX_NOTIFICATION_ACTIONS = 3

/** Every notification button, in the order the notification shows them. */
internal val notificationActionIds =
    listOf(NOTIFICATION_ACTION_ARCHIVE, NOTIFICATION_ACTION_MARK_READ, NOTIFICATION_ACTION_MOVE, NOTIFICATION_ACTION_DELETE)

private val defaultNotificationActions =
    setOf(NOTIFICATION_ACTION_ARCHIVE, NOTIFICATION_ACTION_MARK_READ, NOTIFICATION_ACTION_DELETE)

internal fun loadNotificationActions(prefs: AppPreferences): Set<String> = prefs.getStringSet(NOTIFICATION_ACTIONS_PREF, defaultNotificationActions).intersect(notificationActionIds.toSet())

internal const val POLL_INTERVAL_MINUTES_PREF = "poll_interval_minutes_v1"
internal const val SEND_SHORTCUT_PREF = "send_shortcut_v1"
internal const val MARK_AS_READ_AFTER_PREF = "mark_as_read_after_v1"
internal const val CONVERSATION_LAYOUT_PREF = "conversation_layout_v1"
internal const val APP_FONT_SCALE_PREF = "app_font_scale_v1"
internal const val MESSAGE_FONT_SCALE_PREF = "message_font_scale_v1"
internal const val APP_LANGUAGE_PREF = "app_language_v1"

// The language mail is translated into, once the reader has picked one.
internal const val MAIL_TRANSLATION_TARGET_PREF = "mail_translation_target_v1"
internal const val MAIL_TRANSLATION_ENGINE_PREF = "mail_translation_engine_v1"
internal const val HIDDEN_NAV_ACCOUNTS_PREF = "hidden_navigation_accounts_v1"
internal const val KANBAN_COLUMN_WIDTH_PREF = "kanban_column_width_v1"
internal const val STARTUP_TARGET_PREF = "startup_target_v1"
internal const val LAST_TOP_SCREEN_PREF = "last_top_screen_v1"
internal const val LAST_MAIL_ACCOUNT_PREF = "last_mail_account_v1"
internal const val LAST_MAIL_FOLDER_PREF = "last_mail_folder_v1"

// Parent folders collapsed in the folder pickers, as folderCollapseKey makes
// them. Per device, so cache-only like the last opened folder.
internal const val COLLAPSED_FOLDERS_PREF = "collapsed_folders_v1"
internal const val OAUTH_PENDING_PROVIDER_PREF = "oauth_pending_provider_v1"
internal const val OAUTH_PENDING_STATE_PREF = "oauth_pending_state_v1"
internal const val OAUTH_PENDING_VERIFIER_PREF = "oauth_pending_verifier_v1"
internal const val OAUTH_PENDING_REDIRECT_URI_PREF = "oauth_pending_redirect_uri_v1"
internal const val OAUTH_PENDING_EMAIL_PREF = "oauth_pending_email_v1"
internal const val OAUTH_PENDING_SERVICE_ACCOUNT_PREF = "oauth_pending_service_account_v1"

internal data class PendingOAuthFlow(
    val provider: String,
    val state: String,
    val verifier: String,
    val redirectUri: String,
    val email: String,
    /** A Google Calendar or Contacts account being reconnected; empty for a
     *  new one, and for a mailbox sign-in. */
    val serviceAccountId: String = "",
)

internal const val KANBAN_COLUMN_MIN_WIDTH = 240
internal const val KANBAN_COLUMN_DEFAULT_WIDTH = 320
internal const val KANBAN_COLUMN_MAX_WIDTH = 520
internal const val KANBAN_COLUMN_WIDTH_STEP = 20

internal data class MailboxLoadResult(
    val folders: List<FolderSummary>,
    val folder: String,
    val threads: List<ThreadSummary>,
    val unreadCount: Int? = null,
    val nextCursor: String = "",
    val accountCursors: Map<String, String> = emptyMap(),
    val folderSynced: Boolean? = null,
    val searchIncomplete: Boolean = false,
    // Per-account header depth these threads were read at. Cached with the
    // mailbox so switching away and back keeps the pages the user paged in.
    // Loaders leave it at the default; the mailbox sets it when caching.
    val pageDepth: Int = MAILBOX_PAGE_SIZE,
    val unsyncedFolders: List<Pair<String, String>> = emptyList(),
)

internal data class MailboxCacheKey(
    val accountId: String,
    val folderId: String,
    val query: String,
    val filter: FilterMode,
    val attachmentsOnly: Boolean = false,
    val searchScope: SearchScope = SearchScope.All,
)

/** See `MeronMobileState.deferredMailboxReload`. `refreshSearch` is kept so a
 *  live search that stepped aside is re-run as one, not as the cache read that
 *  would only schedule it again. */
internal data class DeferredMailboxReload(
    val key: MailboxCacheKey,
    val refreshSearch: Boolean,
    val syncUnfetched: Boolean = false,
)

internal data class KanbanColumnSpec(
    val accountId: String,
    val folderId: String,
    /** Set on a saved search column: it always lists this folder's matches. */
    val query: String = "",
)

/** The tag a column lists, when its saved search is exactly one `tag:` term. */
internal fun kanbanColumnTag(column: KanbanColumnSpec): String? {
    // The unified Starred view filters its own list: a tag alone can't join it.
    if (isUnifiedStarredColumn(column)) return null
    return Regex("""^tag:([^\s"]+)$""")
        .find(column.query)
        ?.groupValues
        ?.get(1)
        ?.lowercase()
}

/** Whether a column's saved search uses tags at all, alone or among other terms. */
internal fun kanbanColumnReadsTags(column: KanbanColumnSpec): Boolean = Regex("""(^|\s)tag:\S""", RegexOption.IGNORE_CASE).containsMatchIn(column.query)

/** A Trash or Junk folder awaiting "empty folder" confirmation. [column] is set
 *  when the action came from a Kanban column, so that column is refreshed after. */
internal data class EmptyFolderTarget(
    val accountId: String,
    val folderId: String,
    val folderName: String,
    val role: String,
    val column: KanbanColumnSpec? = null,
)

/** A folder awaiting "delete folder" confirmation. [nested] is how many
 *  subfolders would go with it, which the dialog spells out. [column] is set when
 *  the action came from a Kanban column, so that column is dropped from the
 *  board. */
internal data class DeleteFolderTarget(
    val accountId: String,
    val folderId: String,
    val folderName: String,
    val nested: Int = 0,
    val column: KanbanColumnSpec? = null,
)

/** Where a folder made by a "new folder" action shows up once it exists. The
 *  board placements apply only while [boardId] is still the active board. */
internal sealed interface NewFolderPlacement {
    /** As a new column, from the add-column dialog. */
    data class AddColumn(
        val boardId: String,
    ) : NewFolderPlacement

    /** In place of [column], as picking it in the column's folder switcher would. */
    data class SwitchColumn(
        val boardId: String,
        val column: KanbanColumnSpec,
    ) : NewFolderPlacement

    /** In the mail view, unless it moved on from [folderId] while the server
     *  made the folder. */
    data class OpenMailbox(
        val folderId: String,
    ) : NewFolderPlacement

    /** As the destination of a move or copy, unless the prompt was dismissed
     *  while the server made the folder. */
    class Transfer(
        val onCreated: (FolderSummary) -> Unit,
    ) : NewFolderPlacement
}

/** An account awaiting a new folder's name. Not a data class: asking again for
 *  the same place is another prompt, which an earlier one's answer must not close. */
internal class NewFolderTarget(
    val account: AccountSummary,
    val placement: NewFolderPlacement,
)

/** A folder awaiting its new name. [folderName] is its own (leaf) name, the
 *  part the dialog edits; [parent] is the path above it, kept as it is. */
internal data class RenameFolderTarget(
    val accountId: String,
    val folderId: String,
    val folderName: String,
    val parent: String,
)

/** A conversation beside the open one, read ahead for swiping over to it.
 *  [stamp] is the summary's date when it was read: a newer one means new mail
 *  arrived since, and the preview is read again. */
internal data class ThreadPreview(
    val page: ThreadReadPage,
    val stamp: Long,
)

/** The list a conversation was opened from, which swiping it sideways pages through. */
internal sealed interface ThreadBrowseSource {
    data object MailList : ThreadBrowseSource

    data class KanbanColumn(
        val column: KanbanColumnSpec,
    ) : ThreadBrowseSource
}

internal data class KanbanBoardSpec(
    val id: String,
    val name: String,
    val columns: List<KanbanColumnSpec>,
    val avatarUrl: String = "",
    val wallpaperPresetId: String = "",
    val wallpaperUrl: String = "",
)

internal data class KanbanColumnState(
    val threads: List<ThreadSummary> = emptyList(),
    val unreadCount: Int? = null,
    val loading: Boolean = false,
    val loadingMore: Boolean = false,
    val error: String? = null,
    val nextCursor: String = "",
    val accountCursors: Map<String, String> = emptyMap(),
    // The search and filters the cursors were issued for: the next page must be
    // asked for with these, not whatever the board shows by then.
    val cursorView: KanbanColumnView = KanbanColumnView(),
    // The limit the listing has been read with so far, page by page. The core's
    // limit counts message headers, which group into fewer threads, so a reload
    // re-reads this many rather than the number of cards shown.
    val readDepth: Int = MAILBOX_PAGE_SIZE,
)

internal data class KanbanColumnView(
    val query: String = "",
    val filter: FilterMode = FilterMode.All,
    val attachmentsOnly: Boolean = false,
    val searchScope: SearchScope = SearchScope.Folder,
)

internal data class ConversationParticipant(
    val name: String,
    val email: String,
    val count: Int,
    val isSelf: Boolean,
)
