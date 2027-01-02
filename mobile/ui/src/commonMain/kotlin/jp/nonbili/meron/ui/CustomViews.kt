package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.accountSummaryIsRss
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.jsonObject

/**
 * Core `settings` row holding the custom views.
 *
 * Shared with desktop, and read and kept up by the core itself (it follows
 * folder renames and deletions), so it is neither namespaced under `mobile.`
 * nor a registry entry.
 */
internal const val CUSTOM_VIEWS_SETTING_KEY = "custom_views"

/** What an account id starts with when it addresses a view; the core reads it too. */
private const val VIEW_ACCOUNT_PREFIX = "view:"

internal const val GROUP_BY_PERSON = "person"
internal const val GROUP_BY_PERSON_ACCOUNT = "personAccount"

internal const val INCLUDE_AUTOMATED = "automated"
internal const val INCLUDE_NEWSLETTERS = "newsletters"

/** One mailbox a custom view lists. */
@Serializable
internal data class CustomViewFolder(
    val accountId: String,
    val folderId: String,
)

/**
 * A named list of folders, from any mail accounts, read as one list. With a
 * [query] it is a saved search: only the mail of those folders that matches,
 * which the core reads it with.
 */
@Serializable
internal data class CustomView(
    val id: String,
    val name: String,
    val folders: List<CustomViewFolder> = emptyList(),
    val query: String = "",
    /** [GROUP_BY_PERSON] or [GROUP_BY_PERSON_ACCOUNT] when the view lists people, not threads. */
    val groupBy: String = "",
    /** What a list of people takes in of senders never written to, beyond personal
     *  mail: [INCLUDE_AUTOMATED], [INCLUDE_NEWSLETTERS]. Others are a newer version's. */
    val include: List<String> = emptyList(),
    /** The view's image on desktop's side rail; kept so an edit here doesn't drop it. */
    val avatarUrl: String = "",
) {
    val isSavedSearch: Boolean get() = query.isNotBlank()

    /** As the core tells it: a saved search lists the mail that matches. */
    val listsPeople: Boolean get() = !isSavedSearch && (groupBy == GROUP_BY_PERSON || groupBy == GROUP_BY_PERSON_ACCOUNT)

    /** Whether someone the user writes to from several accounts has a row for each. */
    val keepsAccountsApart: Boolean get() = groupBy == GROUP_BY_PERSON_ACCOUNT

    /** Whether only the name or image of [other] can differ. */
    fun listsSameAs(other: CustomView): Boolean = folders == other.folders && query == other.query && groupBy == other.groupBy && include == other.include
}

internal fun viewAccountId(viewId: String): String = VIEW_ACCOUNT_PREFIX + viewId

/** The view an account id addresses, or "" for anything else. */
internal fun viewIdOf(accountId: String): String = if (accountId.startsWith(VIEW_ACCOUNT_PREFIX)) accountId.removePrefix(VIEW_ACCOUNT_PREFIX) else ""

internal fun isViewAccount(accountId: String): Boolean = viewIdOf(accountId).isNotEmpty()

/** A pseudo-account whose list merges several mailboxes: unified, or a view. */
internal fun isMergedAccount(accountId: String): Boolean = accountId == UNIFIED_ACCOUNT_ID || isViewAccount(accountId)

private val customViewsJson = Json { ignoreUnknownKeys = true }

/**
 * The views in an `app.prefsGet` response. A row this build can't read throws
 * rather than reading as none: an edit writes the whole list back.
 */
internal fun parseCustomViews(responseJson: String): List<CustomView> {
    val root = customViewsJson.parseToJsonElement(responseJson).jsonObject
    val prefs = (root["result"] as? JsonObject ?: root)["prefs"] as? JsonObject
    val row = prefs?.get(CUSTOM_VIEWS_SETTING_KEY)?.takeUnless { it is JsonNull } ?: return emptyList()
    // Ids key the drawer's rows, where a repeat would crash composition.
    return customViewsJson.decodeFromJsonElement<List<CustomView>>(row).distinctBy { it.id }
}

internal fun encodeCustomViews(views: List<CustomView>): String = customViewsJson.encodeToString(views)

/** One key per mailbox; the inbox answers to any casing. */
internal fun customViewFolderKey(folder: CustomViewFolder): String = "${folder.accountId}\n${if (folder.folderId.equals(INBOX_FOLDER, ignoreCase = true)) INBOX_FOLDER else folder.folderId}"

/**
 * The folders of [view] its list shows: leaves out accounts this device does
 * not have and folders their server no longer lists, as the core does.
 */
internal fun shownViewFolders(
    view: CustomView?,
    accounts: List<AccountSummary>,
    foldersByAccount: Map<String, List<FolderSummary>>,
): List<CustomViewFolder> {
    val known = accounts.filterNot(::accountSummaryIsRss).map { it.id }.toSet()
    return view
        ?.folders
        .orEmpty()
        .filter { folder ->
            val names = foldersByAccount[folder.accountId].orEmpty().map { it.name }
            folder.accountId in known &&
                (
                    // An account not listed yet has at most its inbox.
                    names.all { it.equals(INBOX_FOLDER, ignoreCase = true) } ||
                        names.any { kanbanFolderIdsEqual(it, folder.folderId) } ||
                        folder.folderId.equals(INBOX_FOLDER, ignoreCase = true)
                )
        }.distinctBy(::customViewFolderKey)
}

/**
 * [stored] with what the user changed from [before] to [after]: a folder renamed
 * or deleted, or an edit from another device, since the editor opened stays.
 */
internal fun mergeCustomViewEdit(
    stored: CustomView,
    before: CustomView,
    after: CustomView,
): CustomView {
    val had = before.folders.map(::customViewFolderKey).toSet()
    val has = after.folders.map(::customViewFolderKey).toSet()
    val kept = stored.folders.filterNot { customViewFolderKey(it) in had - has }
    val added = after.folders.filterNot { customViewFolderKey(it) in had }
    // One choice: a search over people would list neither as chosen.
    val lists = if (after.query == before.query && after.groupBy == before.groupBy) stored else after
    return stored.copy(
        name = if (after.name == before.name) stored.name else after.name,
        folders = (kept + added).distinctBy(::customViewFolderKey),
        query = lists.query,
        groupBy = lists.groupBy,
        include = (stored.include - (before.include - after.include.toSet()).toSet() + (after.include - before.include.toSet())).distinct(),
    )
}

/** [CustomView.groupBy] of a view edited to list [people] or not, someone once
 *  for each account if those are kept [apart]. A grouping this version doesn't
 *  know stays while messages are listed. */
internal fun editedGroupBy(
    before: String,
    people: Boolean,
    apart: Boolean,
): String =
    when {
        people -> if (apart) GROUP_BY_PERSON_ACCOUNT else GROUP_BY_PERSON
        before == GROUP_BY_PERSON || before == GROUP_BY_PERSON_ACCOUNT -> ""
        else -> before
    }

/** [CustomView.include] with each of [chosen] in it or not, and the rest as it was. */
internal fun editedInclude(
    before: List<String>,
    chosen: Map<String, Boolean>,
): List<String> = before.filterNot { it in chosen } + chosen.filterValues { it }.keys

/** Unread mail across a view's folders, from the cached folder counts. A saved
 *  search has none to tell: its folders' counts include mail it does not list.
 *  Nor has a list of people, whose count is [PeopleState.unread]. */
internal fun viewUnread(
    view: CustomView,
    folders: List<FolderSummary>,
): Int {
    if (view.isSavedSearch || view.listsPeople) return 0
    val byAccount = folders.groupBy { it.accountId }
    return view.folders.distinctBy(::customViewFolderKey).sumOf { folderUnread(byAccount[it.accountId], it.folderId) }
}
