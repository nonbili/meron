package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.accountSummaryIsRss
import jp.nonbili.meron.shared.threadIdIsRss

/**
 * A folder in the hierarchy built from IMAP path names. [folder] is null for a
 * structural node — a path segment that only exists as a parent of real folders.
 * [path] is the node's wire path, which names it even when it has no folder.
 */
internal data class FolderTreeNode(
    val name: String,
    val folder: FolderSummary?,
    val children: List<FolderTreeNode>,
    val path: String = folder?.name ?: name,
)

/** A tree node paired with its depth, for rendering the tree as a flat list. */
internal data class FolderTreeRow(
    val node: FolderTreeNode,
    val depth: Int,
)

/**
 * A folder's own decoded name, without the parent path it is nested under
 * ("Now" for "[Gmail]/Now"). Only the server-reported delimiter splits it:
 * without one the namespace is flat and punctuation is part of the name.
 */
internal fun folderLeafName(folder: FolderSummary): String = folder.delimiter.takeIf { it.isNotEmpty() }?.let(folder.displayName::substringAfterLast) ?: folder.displayName

/**
 * How a thread row names the folder it lives in, for lists that mix folders:
 * the translated [inboxLabel] for the inbox, else the folder's decoded leaf
 * name, falling back to the bare id while folders are not loaded yet.
 */
internal fun threadFolderLabel(
    folderId: String,
    folders: List<FolderSummary>,
    inboxLabel: String,
): String {
    val folder = folders.firstOrNull { it.name == folderId } ?: folders.firstOrNull { it.name.equals(folderId, ignoreCase = true) }
    if (folder?.role == INBOX_FOLDER || folderId.equals(INBOX_FOLDER, ignoreCase = true)) return inboxLabel
    return folder?.let(::folderLeafName) ?: folderId
}

/**
 * Display name for a thread's folder when it differs from the folder being
 * viewed — e.g. an Archive or Sent result inside an all-folders search from
 * Inbox. Returns null when the thread lives in the viewed folder, for starred
 * views, or for RSS feeds.
 */
internal fun foreignFolderLabel(
    thread: ThreadSummary,
    viewedAccountId: String,
    viewedFolderId: String,
    folders: List<FolderSummary>,
    foldersByAccount: Map<String, List<FolderSummary>>,
    accounts: List<AccountSummary>,
    inboxLabel: String,
): String? {
    if (thread.folder.isBlank() || viewedFolderId.isBlank()) return null
    if (viewedAccountId == UNIFIED_ACCOUNT_ID && isUnifiedStarredFolder(viewedFolderId)) return null
    val account = accounts.firstOrNull { it.id == thread.accountId }
    if (account != null && accountSummaryIsRss(account)) return null
    if (threadIdIsRss(thread.id)) return null

    if (viewedAccountId == UNIFIED_ACCOUNT_ID) {
        val role = unifiedFolderRole(viewedFolderId)
        val accountFolders = foldersByAccount[thread.accountId].orEmpty()
        val expected = unifiedAccountFolder(accountFolders, role)
        if (expected != null) {
            if (kanbanFolderIdsEqual(expected, thread.folder)) return null
        } else if (thread.folderRole.equals(role, ignoreCase = true) || kanbanFolderIdsEqual(role, thread.folder)) {
            return null
        }
    } else if (!isViewAccount(viewedAccountId) && kanbanFolderIdsEqual(viewedFolderId, thread.folder)) {
        // A custom view merges folders, so each of its rows names its own.
        return null
    }

    val knownFolders = foldersByAccount[thread.accountId].orEmpty() + folders
    return threadFolderLabel(thread.folder, knownFolders, inboxLabel)
}

/** Pick the hierarchy delimiter: prefer the server-reported one, else infer. */
internal fun folderTreeDelimiter(folders: List<FolderSummary>): String =
    when {
        folders.any { it.delimiter.isNotEmpty() } -> folders.first { it.delimiter.isNotEmpty() }.delimiter
        folders.any { it.name.contains('/') } -> "/"
        folders.any { it.name.contains('.') } -> "."
        else -> "/"
    }

/**
 * The folder a "delete folder" action may target: an ordinary folder of a single
 * account. Special-use folders carry the app's own routing
 * (Inbox/Sent/Drafts/Trash/Junk/Archive), and that rules out a parent holding one
 * as well, because deleting a folder takes everything nested under it too. The
 * core re-checks both rules.
 */
internal fun deletableFolder(
    folders: List<FolderSummary>,
    accountId: String,
    folderId: String,
): FolderSummary? {
    if (accountId == UNIFIED_ACCOUNT_ID) return null
    val folder = folders.firstOrNull { it.accountId == accountId && it.name == folderId } ?: return null
    if (folder.role != "folder") return null
    if (nestedFolders(folders, accountId, folderId).any { it.role != "folder" }) return null
    return folder
}

/** Whether a feed account offers folders to switch between: once it has any
 *  besides its Inbox, or while a folder of its own is shown. */
internal fun feedFoldersOffered(
    folders: List<FolderSummary>,
    folderId: String,
): Boolean = folders.any { it.role != INBOX_FOLDER } || !folderId.equals(INBOX_FOLDER, ignoreCase = true)

/** Whether mail can arrive in this folder unseen: not the inbox (always
 *  watched) and not a place mail is only ever put by the user. */
internal fun FolderSummary.isNotifiable(): Boolean = role !in setOf("inbox", "drafts", "sent", "trash", "junk")

/** The folder [folderId] names when it can be opted in to background sync and
 *  new-mail notifications: a real mailbox of one account that is neither the
 *  inbox (always watched) nor a place mail does not arrive in. */
internal fun notifiableFolder(
    folders: List<FolderSummary>,
    accountId: String,
    folderId: String,
): FolderSummary? {
    if (accountId == UNIFIED_ACCOUNT_ID) return null
    val folder = folders.firstOrNull { it.accountId == accountId && it.name == folderId } ?: return null
    return folder.takeIf { it.isNotifiable() }
}

/** The folders nested under [folderId], which a delete of it would take along. */
internal fun nestedFolders(
    folders: List<FolderSummary>,
    accountId: String,
    folderId: String,
): List<FolderSummary> {
    // A feed folder holds no other: its name's "/" nests nothing.
    if (accountId.startsWith("rss-")) return emptyList()
    val prefix = folderId + folderTreeDelimiter(folders)
    return folders.filter { it.accountId == accountId && it.name != folderId && it.name.startsWith(prefix) }
}

private class MutableFolderTreeNode(
    val name: String,
    val path: String,
    var folder: FolderSummary? = null,
    val children: MutableList<MutableFolderTreeNode> = mutableListOf(),
) {
    fun toNode(): FolderTreeNode = FolderTreeNode(name, folder, children.map { it.toNode() }, path)
}

/** Group folders into a tree by splitting their names on the hierarchy delimiter. */
internal fun buildFolderTree(folders: List<FolderSummary>): List<FolderTreeNode> {
    val delimiter = folderTreeDelimiter(folders)
    // A feed account's folders do not nest: a "/" in one's name is just a "/".
    val flat = folders.any { it.accountId.startsWith("rss-") }
    val roots = mutableListOf<MutableFolderTreeNode>()
    val byPath = mutableMapOf<String, MutableFolderTreeNode>()
    folders.forEach { folder ->
        val segments =
            if (flat) {
                listOf(folder.name)
            } else {
                folder.name
                    .split(delimiter)
                    .filter { it.isNotEmpty() }
                    .ifEmpty { listOf(folder.name) }
            }
        // Paths stay on the wire name (folder identity); labels come from the
        // decoded one. A decoded segment can itself contain the delimiter, so
        // only use the decoded split when it lines up segment for segment.
        val displaySegments =
            if (flat) {
                listOf(folder.displayName)
            } else {
                folder.displayName
                    .split(delimiter)
                    .filter { it.isNotEmpty() }
                    .takeIf { it.size == segments.size }
            }
        var siblings = roots
        var path = ""
        segments.forEachIndexed { index, segment ->
            path = if (path.isEmpty()) segment else "$path$delimiter$segment"
            val node =
                byPath.getOrPut(path) {
                    MutableFolderTreeNode(displaySegments?.get(index) ?: segment, path).also { siblings.add(it) }
                }
            // The final segment is the real folder; intermediates may be structural.
            if (index == segments.lastIndex) node.folder = folder
            siblings = node.children
        }
    }
    return roots.map { it.toNode() }
}

/**
 * Depth-first flattening of [nodes], so the tree can be laid out as menu rows.
 * The children of a node whose path is in [collapsed] are left out.
 */
internal fun flattenFolderTree(
    nodes: List<FolderTreeNode>,
    depth: Int = 0,
    collapsed: Set<String> = emptySet(),
): List<FolderTreeRow> =
    nodes.flatMap { node ->
        val children = if (node.path in collapsed) emptyList() else flattenFolderTree(node.children, depth + 1, collapsed)
        listOf(FolderTreeRow(node, depth)) + children
    }

/** A row of a destination picker; one that can't be picked only names a parent. */
internal data class DestinationFolderRow(
    val node: FolderTreeNode,
    val depth: Int,
    val pickable: Boolean,
)

/**
 * The folder tree as a move or copy picker lists it. A folder that is
 * [excluded], or a parent that is no folder itself, stays only while something
 * under it can be picked.
 */
internal fun destinationFolderRows(
    folders: List<FolderSummary>,
    excluded: (FolderSummary) -> Boolean,
): List<DestinationFolderRow> {
    fun rows(
        node: FolderTreeNode,
        depth: Int,
    ): List<DestinationFolderRow> {
        val pickable = node.folder?.let { !excluded(it) } ?: false
        val nested = node.children.flatMap { rows(it, depth + 1) }
        return if (pickable || nested.isNotEmpty()) listOf(DestinationFolderRow(node, depth, pickable)) + nested else emptyList()
    }
    return buildFolderTree(folders).flatMap { rows(it, 0) }
}

/** Unread mail in the folders nested under [node], which a collapsed row stands for. */
internal fun nestedUnread(node: FolderTreeNode): Int = node.children.sumOf { (it.folder?.unread ?: 0) + nestedUnread(it) }
