package jp.nonbili.meron.ui

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.add
import kotlinx.serialization.json.addJsonObject
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put
import kotlin.uuid.ExperimentalUuidApi
import kotlin.uuid.Uuid

/** What the account of a column of chats starts with; it is a chat account's id after that. */
private const val CHAT_SOURCE_PREFIX = "chat:"

private val kanbanJson = Json { ignoreUnknownKeys = true }

private fun String.orFallback(fallback: String) = ifBlank { fallback }

/**
 * A board's stored preset, blank for none. Plain is the board's unset state, not
 * a style of its own: the picker shows it selected when nothing is set, and any
 * preset makes the board styled, so a stored Plain would leave no way back to
 * the default board. Desktop's boardWallpaper() makes the same call.
 */
internal fun boardWallpaperPresetId(presetId: String): String = presetId.trim().takeUnless { it == "plain" }.orEmpty()

@OptIn(ExperimentalUuidApi::class)
internal fun parseKanbanBoards(raw: String): List<KanbanBoardSpec> {
    if (raw.isBlank()) return emptyList()
    return runCatching {
        val array = kanbanJson.parseToJsonElement(raw) as? JsonArray ?: return emptyList()
        array.mapNotNull { element ->
            val obj = element.jsonObject
            val id = (obj["id"]?.asStringOrEmpty()).orEmpty().orFallback("kb-${Uuid.random()}")
            val name = (obj["name"]?.asStringOrEmpty()).orEmpty().orFallback("Kanban board")
            val avatarUrl = obj["avatarUrl"]?.asStringOrEmpty().orEmpty()
            val wallpaper = obj["wallpaper"]?.let { runCatching { it.jsonObject }.getOrNull() }
            val wallpaperPresetId = boardWallpaperPresetId(wallpaper?.get("presetId")?.asStringOrEmpty().orEmpty())
            val wallpaperUrl = wallpaper?.get("url")?.asStringOrEmpty().orEmpty()
            val columns =
                (obj["columns"]?.let { runCatching { it.jsonArray }.getOrNull() } ?: JsonArray(emptyList()))
                    .mapNotNull { col ->
                        val colObj = runCatching { col.jsonObject }.getOrNull() ?: return@mapNotNull null
                        val accountId = colObj["accountId"]?.asStringOrEmpty().orEmpty()
                        val folderId = colObj["folderId"]?.asStringOrEmpty().orEmpty()
                        val query = normalizeKanbanColumnQuery(colObj["query"]?.asStringOrEmpty().orEmpty())
                        if (accountId.isNotBlank() && folderId.isNotBlank()) KanbanColumnSpec(accountId, folderId, query) else null
                    }.distinctBy(::kanbanColumnKey)
            // Desktop's columns of chats: not shown here, but not lost either.
            val (chats, mail) = columns.withIndex().partition { (_, column) -> column.accountId.startsWith(CHAT_SOURCE_PREFIX) }
            KanbanBoardSpec(id, name, mail.map { it.value }, avatarUrl, wallpaperPresetId, wallpaperUrl, chats)
        }
    }.getOrDefault(emptyList())
}

private fun kotlinx.serialization.json.JsonElement.asStringOrEmpty(): String = runCatching { (this as kotlinx.serialization.json.JsonPrimitive).content }.getOrDefault("")

internal fun serializeKanbanBoards(boards: List<KanbanBoardSpec>): String =
    buildJsonArray {
        boards.forEach { board ->
            addJsonObject {
                put("id", board.id)
                put("name", board.name)
                put(
                    "columns",
                    buildJsonArray {
                        val columns = board.columns.toMutableList()
                        board.chatColumns.forEach { (at, column) -> columns.add(minOf(at, columns.size), column) }
                        columns.forEach { column ->
                            addJsonObject {
                                put("accountId", column.accountId)
                                put("folderId", column.folderId)
                                if (column.query.isNotBlank()) put("query", column.query)
                            }
                        }
                    },
                )
                if (board.avatarUrl.isNotBlank()) put("avatarUrl", board.avatarUrl)
                when {
                    board.wallpaperUrl.isNotBlank() -> {
                        put(
                            "wallpaper",
                            buildJsonObject {
                                put("kind", "custom")
                                put("url", board.wallpaperUrl)
                            },
                        )
                    }

                    board.wallpaperPresetId.isNotBlank() -> {
                        put(
                            "wallpaper",
                            buildJsonObject {
                                put("kind", "preset")
                                put("presetId", board.wallpaperPresetId)
                            },
                        )
                    }
                }
            }
        }
    }.toString()

internal fun ensureKanbanDefaults(
    prefs: AppPreferences,
    boards: List<KanbanBoardSpec>,
    accounts: List<jp.nonbili.meron.shared.AccountSummary>,
): List<KanbanBoardSpec> {
    // Only seed default columns for a brand-new board. Existing boards are left
    // exactly as the user arranged them — re-adding the unified inbox (or a
    // per-account inbox) here would undo deliberate removals on every restart.
    if (boards.isNotEmpty()) return boards
    // A stored (even empty) list means the user has boards of their own, or
    // deleted every one of them; only a profile that never stored any gets the
    // starter board, otherwise deleting the last board would undo itself.
    if (prefs.getString(KANBAN_BOARDS_PREF, "").isNotBlank()) return boards
    // The starter board is stored, so it is named in the app's language once.
    val name = localizedString(loadAppLanguageTag(prefs).ifBlank { "en" }, "kanban.board.defaultName")
    val next = listOf(defaultKanbanBoard(accounts, name))
    saveKanbanBoards(prefs, next)
    return next
}

internal fun saveKanbanBoards(
    prefs: AppPreferences,
    boards: List<KanbanBoardSpec>,
) = prefs.putString(KANBAN_BOARDS_PREF, serializeKanbanBoards(boards))

internal fun loadActiveKanbanBoardId(prefs: AppPreferences): String = prefs.getString(ACTIVE_KANBAN_BOARD_PREF, "")

internal fun saveActiveKanbanBoardId(
    prefs: AppPreferences,
    boardId: String,
) = prefs.putString(ACTIVE_KANBAN_BOARD_PREF, boardId)

internal fun loadKanbanFilter(prefs: AppPreferences): FilterMode =
    when (prefs.getString(KANBAN_FILTER_PREF, "all")) {
        "unread" -> FilterMode.Unread
        "starred" -> FilterMode.Starred
        else -> FilterMode.All
    }

internal fun saveKanbanFilter(
    prefs: AppPreferences,
    filter: FilterMode,
) = prefs.putString(
    KANBAN_FILTER_PREF,
    when (filter) {
        FilterMode.All -> "all"
        FilterMode.Unread -> "unread"
        FilterMode.Starred -> "starred"
    },
)

internal fun loadKanbanAttachmentsOnly(prefs: AppPreferences): Boolean = prefs.getBoolean(KANBAN_ATTACHMENTS_PREF, false)

internal fun saveKanbanAttachmentsOnly(
    prefs: AppPreferences,
    on: Boolean,
) = prefs.putBoolean(KANBAN_ATTACHMENTS_PREF, on)

internal fun loadKanbanSearch(prefs: AppPreferences): String = prefs.getString(KANBAN_SEARCH_PREF, "")

internal fun saveKanbanSearch(
    prefs: AppPreferences,
    search: String,
) = prefs.putString(KANBAN_SEARCH_PREF, search)

internal fun loadKanbanSearchScope(prefs: AppPreferences): String = prefs.getString(KANBAN_SEARCH_SCOPE_PREF, "all").ifBlank { "all" }

internal fun saveKanbanSearchScope(
    prefs: AppPreferences,
    scope: String,
) = prefs.putString(KANBAN_SEARCH_SCOPE_PREF, scope.ifBlank { "all" })

internal fun loadKanbanSearchFolderScope(prefs: AppPreferences): SearchScope = parseSearchScope(prefs.getString(KANBAN_SEARCH_FOLDER_SCOPE_PREF, ""), SearchScope.Folder)

internal fun saveKanbanSearchFolderScope(
    prefs: AppPreferences,
    scope: SearchScope,
) = prefs.putString(KANBAN_SEARCH_FOLDER_SCOPE_PREF, scope.protocolValue())
