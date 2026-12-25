package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.FolderSummary
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

class FolderTreeTest {
    private fun folder(name: String) = FolderSummary(accountId = "acc1", name = name)

    @Test
    fun nestsFoldersUnderTheirParentPath() {
        val tree = buildFolderTree(listOf(folder("INBOX"), folder("Work/Clients"), folder("Work/Clients/Acme"), folder("Work")))

        assertEquals(listOf("INBOX", "Work"), tree.map { it.name })
        val work = tree.last()
        assertEquals(listOf("Clients"), work.children.map { it.name })
        assertEquals(
            listOf("Acme"),
            work.children
                .first()
                .children
                .map { it.name },
        )
        assertEquals(
            "Work/Clients/Acme",
            work.children
                .first()
                .children
                .first()
                .folder
                ?.name,
        )
    }

    @Test
    fun prefersTheServerReportedDelimiterOverInference() {
        val folders =
            listOf(
                FolderSummary(accountId = "acc1", name = "INBOX", delimiter = "."),
                FolderSummary(accountId = "acc1", name = "INBOX.Work", delimiter = "."),
            )

        assertEquals(".", folderTreeDelimiter(folders))
        val inbox = buildFolderTree(folders).single()
        assertEquals(listOf("Work"), inbox.children.map { it.name })
    }

    @Test
    fun infersTheDelimiterWhenTheServerReportsNone() {
        assertEquals("/", folderTreeDelimiter(listOf(folder("Work/Clients"))))
        assertEquals(".", folderTreeDelimiter(listOf(folder("INBOX.Work"))))
        assertEquals("/", folderTreeDelimiter(listOf(folder("INBOX"))))
    }

    @Test
    fun labelsNodesWithTheDecodedNameAndKeepsWirePathsForIdentity() {
        val encoded = FolderSummary(accountId = "acc1", name = "Work/gds-&AOQA5A--envoy&AOk-s", displayName = "Work/gds-ää-envoyés")

        val work = buildFolderTree(listOf(folder("Work"), encoded)).single()

        assertEquals(listOf("gds-ää-envoyés"), work.children.map { it.name })
        assertEquals(
            "Work/gds-&AOQA5A--envoy&AOk-s",
            work.children
                .single()
                .folder
                ?.name,
        )
    }

    @Test
    fun keepsMissingIntermediatesAsStructuralNodes() {
        val tree = buildFolderTree(listOf(folder("Work/Clients/Acme")))

        val work = tree.single()
        assertNull(work.folder)
        assertEquals(
            "Acme",
            work.children
                .single()
                .children
                .single()
                .name,
        )
    }

    @Test
    fun infersDotDelimiterWhenNoSlashIsUsed() {
        val tree = buildFolderTree(listOf(folder("INBOX.Sent"), folder("INBOX.Drafts")))

        assertEquals(listOf("INBOX"), tree.map { it.name })
        assertEquals(listOf("Sent", "Drafts"), tree.single().children.map { it.name })
    }

    @Test
    fun offersDeleteForAParentAndCountsWhatGoesWithIt() {
        val folders = listOf(folder("INBOX"), folder("Work"), folder("Work/Acme"), folder("Work/Acme/2026"), folder("Workshop"))

        // Nesting is no bar: the delete takes the subtree along. The lookalike
        // sibling that merely shares a name prefix stays out of it.
        assertEquals("Work", deletableFolder(folders, "acc1", "Work")?.name)
        assertEquals(listOf("Work/Acme", "Work/Acme/2026"), nestedFolders(folders, "acc1", "Work").map { it.name })
        assertEquals(0, nestedFolders(folders, "acc1", "Workshop").size)
    }

    @Test
    fun refusesDeleteWhenASpecialUseFolderIsInTheSubtree() {
        val folders =
            listOf(
                FolderSummary(accountId = "acc1", name = "INBOX", role = "inbox"),
                FolderSummary(accountId = "acc1", name = "Mail"),
                FolderSummary(accountId = "acc1", name = "Mail/Archive", role = "archive"),
            )

        assertNull(deletableFolder(folders, "acc1", "INBOX"))
        assertNull(deletableFolder(folders, "acc1", "Mail"))
        assertNull(deletableFolder(folders, UNIFIED_ACCOUNT_ID, "Mail"))
    }

    @Test
    fun flattensDepthFirstWithDepths() {
        val rows = flattenFolderTree(buildFolderTree(listOf(folder("Work"), folder("Work/Acme"), folder("Personal"))))

        assertEquals(listOf("Work" to 0, "Acme" to 1, "Personal" to 0), rows.map { it.node.name to it.depth })
        assertTrue(rows.all { it.node.folder != null })
    }

    @Test
    fun collapsedParentsHideWhatIsNestedUnderThem() {
        val tree =
            buildFolderTree(
                listOf(
                    folder("Work"),
                    folder("Work/Acme").copy(unread = 2),
                    folder("Work/Acme/2026").copy(unread = 3),
                    folder("Clients/Beta"),
                    folder("Personal"),
                ),
            )

        // A structural parent ("Clients", no folder of its own) closes by its path too.
        val rows = flattenFolderTree(tree, collapsed = setOf("Work", "Clients"))

        assertEquals(listOf("Work" to 0, "Clients" to 0, "Personal" to 0), rows.map { it.node.name to it.depth })
        assertEquals(5, nestedUnread(rows.first().node))
        assertEquals(
            listOf("Work", "Acme", "Clients", "Personal"),
            flattenFolderTree(tree, collapsed = setOf("Work/Acme", "Clients")).map { it.node.name },
        )
    }

    @Test
    fun destinationRowsNameSubfoldersUnderTheirParents() {
        val folders =
            listOf("INBOX", "Work", "Work/Acme", "Clients/Globex", "Personal")
                .map { FolderSummary(accountId = "acc1", name = it, delimiter = "/") }

        fun rows(current: String) = destinationFolderRows(folders) { it.name == current }.map { Triple(it.node.name, it.depth, it.pickable) }

        assertEquals(
            listOf(
                Triple("INBOX", 0, true),
                // The current folder and a parent that is no folder: labels only.
                Triple("Work", 0, false),
                Triple("Acme", 1, true),
                Triple("Clients", 0, false),
                Triple("Globex", 1, true),
                Triple("Personal", 0, true),
            ),
            rows("Work"),
        )
        // Nothing left to pick under "Clients", so it goes too.
        assertEquals(listOf("INBOX", "Work", "Acme", "Personal"), rows("Clients/Globex").map { it.first })
    }

    @Test
    fun threadFolderLabelTranslatesInboxAndShowsTheDecodedLeaf() {
        val folders =
            listOf(
                FolderSummary(accountId = "acc1", name = "INBOX", role = "inbox"),
                FolderSummary(accountId = "acc1", name = "[Gmail]/Sent Mail", role = "sent", delimiter = "/"),
                FolderSummary(accountId = "acc1", name = "t2/&MMYwuTDI-", displayName = "t2/テスト", delimiter = "/"),
                FolderSummary(accountId = "acc1", name = "a.b"),
            )

        assertEquals("Inbox", threadFolderLabel("INBOX", folders, "Inbox"))
        assertEquals("Inbox", threadFolderLabel("INBOX", emptyList(), "Inbox"))
        assertEquals("Sent Mail", threadFolderLabel("[Gmail]/Sent Mail", folders, "Inbox"))
        assertEquals("テスト", threadFolderLabel("t2/&MMYwuTDI-", folders, "Inbox"))
        // No delimiter: punctuation is part of the name.
        assertEquals("a.b", threadFolderLabel("a.b", folders, "Inbox"))
        // Folders not loaded yet: the bare id rather than nothing.
        assertEquals("Archive", threadFolderLabel("Archive", folders, "Inbox"))
    }

    @Test
    fun feedFoldersDoNotNest() {
        val feeds = listOf("Inbox", "News", "/News", "Tech/AI").map { FolderSummary(accountId = "rss-a", name = it) }
        val tree = buildFolderTree(feeds)
        assertEquals(listOf("Inbox", "News", "/News", "Tech/AI"), tree.map { it.name })
        assertTrue(tree.all { it.children.isEmpty() && it.folder != null })
    }

    @Test
    fun onlyAFeedAccountsFoldersDeleteNotItsInbox() {
        val feeds =
            listOf(
                FolderSummary(accountId = "rss-a", name = "inbox", role = "inbox", displayName = "All feeds"),
                FolderSummary(accountId = "rss-a", name = "News"),
            )
        assertNull(deletableFolder(feeds, "rss-a", "inbox"))
        assertEquals("News", deletableFolder(feeds, "rss-a", "News")?.name)
    }

    @Test
    fun aFeedAccountOffersFoldersOnceItHasAny() {
        val inbox = FolderSummary(accountId = "rss-a", name = "inbox", role = "inbox", displayName = "All feeds")
        assertTrue(!feedFoldersOffered(listOf(inbox), "inbox"))
        assertTrue(feedFoldersOffered(listOf(inbox, FolderSummary(accountId = "rss-a", name = "News")), "inbox"))
        // A folder shown before the list loads still offers the way back.
        assertTrue(feedFoldersOffered(emptyList(), "News"))
    }
}
