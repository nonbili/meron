package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.CloseableHandle
import jp.nonbili.meron.shared.CoreEvent
import jp.nonbili.meron.shared.CoreEventStream
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.MeronCore
import jp.nonbili.meron.shared.MobileCommand
import jp.nonbili.meron.shared.ThreadSummary
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlin.concurrent.Volatile
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotEquals
import kotlin.test.assertNull

class SearchScopeTest {
    @Test
    fun mailboxAndKanbanSearchScopesUseExpectedDefaultsAndPersist() {
        val appPrefs = MemoryAppPreferences()
        val kanbanPrefs = MemoryAppPreferences()

        assertEquals(SearchScope.All, loadMailSearchScope(appPrefs))
        assertEquals(SearchScope.Folder, loadKanbanSearchFolderScope(kanbanPrefs))

        saveMailSearchScope(appPrefs, SearchScope.Folder)
        saveKanbanSearchFolderScope(kanbanPrefs, SearchScope.All)

        assertEquals(SearchScope.Folder, loadMailSearchScope(appPrefs))
        assertEquals(SearchScope.All, loadKanbanSearchFolderScope(kanbanPrefs))
    }

    @Test
    fun scopeIsPartOfMailboxAndKanbanViewKeys() {
        val mailAll = mailboxCacheKey("a", "INBOX", "invoice", FilterMode.All, searchScope = SearchScope.All)
        val mailFolder = mailboxCacheKey("a", "INBOX", "invoice", FilterMode.All, searchScope = SearchScope.Folder)
        assertNotEquals(mailAll, mailFolder)

        val kanbanFolder = KanbanColumnView(query = "invoice", filter = FilterMode.All, searchScope = SearchScope.Folder)
        val kanbanAll = KanbanColumnView(query = "invoice", filter = FilterMode.All, searchScope = SearchScope.All)
        assertNotEquals(kanbanFolder, kanbanAll)
    }

    @Test
    fun mailboxSendsAllScopeByDefaultAndReloadsOnScopeChange() =
        runBlocking {
            val core = RecordingCore()
            val state = newState(core, this)

            // Mailbox defaults to "all".
            state.mailSearch = "receipt"
            state.syncCoreThreads(syncFirst = false)
            waitUntil { core.threadLists.isNotEmpty() && !state.syncing }
            val firstRequest = core.threadLists.first()
            assertEquals("all", firstRequest["scope"]?.jsonPrimitive?.content)

            // Switching mailbox scope to "folder" persists and reloads with "folder".
            state.persistMailSearchScope(SearchScope.Folder)
            waitUntil { core.threadLists.any { it["scope"]?.jsonPrimitive?.content == "folder" } && !state.syncing }
            val folderRequest = core.threadLists.last()
            assertEquals("folder", folderRequest["scope"]?.jsonPrimitive?.content)
        }

    @Test
    fun kanbanSendsFolderScopeByDefaultAndCursorViewTracksScope() =
        runBlocking {
            val core = RecordingCore()
            val state = newState(core, this)
            val column = KanbanColumnSpec(accountId = "a", folderId = "INBOX")
            val key = kanbanColumnKey(column)

            // Kanban defaults to "folder", records scope in cursorView, and loadMore
            // keeps using the cursor's scope even after board scope changes.
            state.kanbanSearch = "receipt"
            state.loadKanbanColumn(column)
            waitUntil { state.kanbanColumns[key]?.nextCursor == "cursor-1" }
            val firstPage = core.threadLists.last()
            assertEquals("folder", firstPage["scope"]?.jsonPrimitive?.content)
            assertEquals(SearchScope.Folder, state.kanbanColumns[key]?.cursorView?.searchScope)

            state.kanbanSearchFolderScope = SearchScope.All
            state.loadMoreKanbanColumn(column)
            waitUntil { core.threadLists.size == 2 }
            val nextPage = core.threadLists.last()
            assertEquals("folder", nextPage["scope"]?.jsonPrimitive?.content)
            assertEquals("cursor-1", nextPage["before_cursor"]?.jsonPrimitive?.content)
        }

    @Test
    fun foreignFolderLabelMarksOnlyThreadsOutsideViewedFolder() {
        val mailAccount = AccountSummary(id = "a", email = "user1@example.com")
        val gmailAccount = AccountSummary(id = "g", email = "user2@example.com")
        val rssAccount = AccountSummary(id = "r", email = "feeds@example.com", engine = "rss")
        val accounts = listOf(mailAccount, gmailAccount, rssAccount)
        val foldersByAccount =
            mapOf(
                "a" to
                    listOf(
                        FolderSummary(accountId = "a", name = "INBOX", role = "inbox"),
                        FolderSummary(accountId = "a", name = "Archive", role = "archive"),
                        FolderSummary(accountId = "a", name = "Work/Projects", displayName = "Work/Projects", delimiter = "/"),
                    ),
                "g" to
                    listOf(
                        FolderSummary(accountId = "g", name = "INBOX", role = "inbox"),
                        FolderSummary(accountId = "g", name = "[Gmail]/Sent Mail", role = "sent", delimiter = "/"),
                        FolderSummary(accountId = "g", name = "[Gmail]/All Mail", role = "archive", delimiter = "/"),
                    ),
            )

        val inboxThread = ThreadSummary(id = "a#INBOX#1", accountId = "a", folder = "INBOX", folderRole = "inbox", subject = "Hi", sender = "Ada")
        val archiveThread = ThreadSummary(id = "a#Archive#2", accountId = "a", folder = "Archive", folderRole = "archive", subject = "Old", sender = "Bob")
        val nestedThread = ThreadSummary(id = "a#Work/Projects#3", accountId = "a", folder = "Work/Projects", subject = "Plan", sender = "Cam")
        val gmailSentThread =
            ThreadSummary(id = "g#[Gmail]/Sent Mail#4", accountId = "g", folder = "[Gmail]/Sent Mail", folderRole = "sent", subject = "Re:", sender = "Dan")
        val rssThread = ThreadSummary(id = "r#rss#1", accountId = "r", folder = "INBOX", subject = "News", sender = "Feed")

        // Single account: same folder (case-insensitive INBOX) returns null; other folders show display/leaf name.
        assertNull(foreignFolderLabel(inboxThread, "a", "inbox", emptyList(), foldersByAccount, accounts, "Inbox"))
        assertEquals("Archive", foreignFolderLabel(archiveThread, "a", "INBOX", emptyList(), foldersByAccount, accounts, "Inbox"))
        assertEquals("Projects", foreignFolderLabel(nestedThread, "a", "INBOX", emptyList(), foldersByAccount, accounts, "Inbox"))
        assertEquals("Inbox", foreignFolderLabel(inboxThread, "a", "Archive", emptyList(), foldersByAccount, accounts, "Inbox"))

        // Unified views compare against each account's folder for that role.
        assertNull(foreignFolderLabel(inboxThread, UNIFIED_ACCOUNT_ID, INBOX_FOLDER, emptyList(), foldersByAccount, accounts, "Inbox"))
        assertEquals("Archive", foreignFolderLabel(archiveThread, UNIFIED_ACCOUNT_ID, INBOX_FOLDER, emptyList(), foldersByAccount, accounts, "Inbox"))
        assertNull(foreignFolderLabel(gmailSentThread, UNIFIED_ACCOUNT_ID, "sent", emptyList(), foldersByAccount, accounts, "Inbox"))
        assertEquals("Sent Mail", foreignFolderLabel(gmailSentThread, UNIFIED_ACCOUNT_ID, INBOX_FOLDER, emptyList(), foldersByAccount, accounts, "Inbox"))
        // Fallback to folderRole when the account's folder list is not yet cached.
        assertNull(foreignFolderLabel(gmailSentThread, UNIFIED_ACCOUNT_ID, "sent", emptyList(), emptyMap(), accounts, "Inbox"))

        // Starred view and RSS never show a foreign-folder chip.
        assertNull(foreignFolderLabel(archiveThread, UNIFIED_ACCOUNT_ID, STARRED_FOLDER, emptyList(), foldersByAccount, accounts, "Inbox"))
        assertNull(foreignFolderLabel(rssThread, "r", "Other", emptyList(), foldersByAccount, accounts, "Inbox"))
    }

    @Test
    fun resolveKanbanColumnMoveUsesCardOriginAndNoopsSameFolder() {
        val mailA = AccountSummary(id = "a", email = "user1@example.com")
        val mailB = AccountSummary(id = "b", email = "user2@example.com")
        val rssA = AccountSummary(id = "r1", email = "feeds1@example.com", engine = "rss")
        val rssB = AccountSummary(id = "r2", email = "feeds2@example.com", engine = "rss")
        val accounts = listOf(mailA, mailB, rssA, rssB)

        // Card from Archive surfaced in an INBOX column via all-folders search.
        val archiveCard = ThreadSummary(id = "a#Archive#1", accountId = "a", folder = "Archive", subject = "Doc", sender = "Ada")
        assertEquals(
            KanbanColumnMoveResolution.Noop,
            resolveKanbanColumnMove(archiveCard, null, KanbanColumnSpec("a", "Archive"), accounts),
        )
        assertEquals(
            KanbanColumnMoveResolution.MoveMail("a", "Archive", "a", "INBOX"),
            resolveKanbanColumnMove(archiveCard, null, KanbanColumnSpec("a", "INBOX"), accounts),
        )
        assertEquals(
            KanbanColumnMoveResolution.MoveMail("a", "Archive", "b", "Archive"),
            resolveKanbanColumnMove(archiveCard, null, KanbanColumnSpec("b", "Archive"), accounts),
        )

        // Case-insensitive INBOX match is also a no-op.
        val inboxCard = ThreadSummary(id = "a#INBOX#2", accountId = "a", folder = "INBOX", subject = "Hi", sender = "Bob")
        assertEquals(
            KanbanColumnMoveResolution.Noop,
            resolveKanbanColumnMove(inboxCard, null, KanbanColumnSpec("a", "inbox"), accounts),
        )

        // Unified target is blocked; RSS same-account is no-op; cross-account RSS moves.
        assertEquals(
            KanbanColumnMoveResolution.Blocked("mobile.status.moveToFolderColumn"),
            resolveKanbanColumnMove(archiveCard, null, KanbanColumnSpec(UNIFIED_ACCOUNT_ID, INBOX_FOLDER), accounts),
        )
        val rssCard = ThreadSummary(id = "r1#rss#1", accountId = "r1", folder = "INBOX", subject = "Post", sender = "Blog")
        assertEquals(
            KanbanColumnMoveResolution.Noop,
            resolveKanbanColumnMove(rssCard, null, KanbanColumnSpec("r1", INBOX_FOLDER), accounts),
        )
        assertEquals(
            KanbanColumnMoveResolution.MoveRss("r1", "r2"),
            resolveKanbanColumnMove(rssCard, null, KanbanColumnSpec("r2", INBOX_FOLDER), accounts),
        )
        // Onto a folder's column, the feed is filed there; onto its own folder's, nothing.
        assertEquals(
            KanbanColumnMoveResolution.MoveRss("r1", "r1", "News"),
            resolveKanbanColumnMove(rssCard, null, KanbanColumnSpec("r1", "News"), accounts),
        )
        assertEquals(
            KanbanColumnMoveResolution.MoveRss("r1", "r2", "News"),
            resolveKanbanColumnMove(rssCard, null, KanbanColumnSpec("r2", "News"), accounts),
        )
        val filedCard = rssCard.copy(folder = "News")
        assertEquals(
            KanbanColumnMoveResolution.Noop,
            resolveKanbanColumnMove(filedCard, null, KanbanColumnSpec("r1", "News"), accounts),
        )
        assertEquals(
            KanbanColumnMoveResolution.MoveRss("r1", "r1", ""),
            resolveKanbanColumnMove(filedCard, null, KanbanColumnSpec("r1", INBOX_FOLDER), accounts),
        )
        assertEquals(
            KanbanColumnMoveResolution.Noop,
            resolveKanbanColumnMove(
                filedCard,
                KanbanColumnSpec("r1", INBOX_FOLDER),
                KanbanColumnSpec("r1", INBOX_FOLDER),
                accounts,
            ),
        )
    }

    @Test
    fun resolveKanbanColumnMoveTagsOnTagColumnsAndRefusesSavedSearches() {
        val accounts =
            listOf(
                AccountSummary(id = "a", email = "user1@example.com"),
                AccountSummary(id = "b", email = "user2@example.com", includedInUnified = false),
            )
        val card = ThreadSummary(id = "a#INBOX#1", accountId = "a", folder = "INBOX", subject = "Doc", sender = "Ada")
        val inbox = KanbanColumnSpec("a", "INBOX")
        val urgent = KanbanColumnSpec(UNIFIED_ACCOUNT_ID, INBOX_FOLDER, query = "tag:urgent")
        val later = KanbanColumnSpec("a", "INBOX", query = "tag:later")

        assertEquals(KanbanColumnMoveResolution.Tag(add = "urgent", remove = null), resolveKanbanColumnMove(card, inbox, urgent, accounts))
        assertEquals(KanbanColumnMoveResolution.Tag(add = "urgent", remove = "later"), resolveKanbanColumnMove(card, later, urgent, accounts))
        assertEquals(KanbanColumnMoveResolution.Noop, resolveKanbanColumnMove(card, urgent, urgent, accounts))
        // Out of a tag column onto the card's own folder only drops the tag.
        assertEquals(KanbanColumnMoveResolution.Tag(add = null, remove = "later"), resolveKanbanColumnMove(card, later, inbox, accounts))
        assertEquals(
            KanbanColumnMoveResolution.MoveMail("a", "INBOX", "a", "Archive", removeTag = "later"),
            resolveKanbanColumnMove(card, later, KanbanColumnSpec("a", "Archive"), accounts),
        )
        // Tag searches skip the trash, and a unified column skips accounts kept out of it.
        assertEquals(
            KanbanColumnMoveResolution.Blocked("kanban.drop.savedSearchTarget"),
            resolveKanbanColumnMove(card.copy(folder = "Trash", folderRole = "trash"), inbox, urgent, accounts),
        )
        assertEquals(
            KanbanColumnMoveResolution.Blocked("kanban.drop.savedSearchTarget"),
            resolveKanbanColumnMove(card.copy(id = "b#INBOX#1", accountId = "b"), null, urgent, accounts),
        )
        assertEquals(
            KanbanColumnMoveResolution.Blocked("kanban.drop.savedSearchTarget"),
            resolveKanbanColumnMove(card, inbox, KanbanColumnSpec("a", "Archive", query = "from:ada"), accounts),
        )
    }

    private suspend fun waitUntil(condition: () -> Boolean) {
        withTimeout(5_000) {
            while (!condition()) delay(5)
        }
    }

    private fun newState(
        core: MeronCore,
        scope: CoroutineScope,
    ): MeronMobileState =
        MeronMobileState(
            scope = scope,
            core = core,
            coreLoaded = true,
            prefs = MemoryAppPreferences(),
            kanbanPrefs = MemoryAppPreferences(),
            services = NoopPlatformServices(),
            locale = NoopLocaleController(),
            mobileHost = DefaultMobileHost(),
            settingsMirror = SettingsMirror(core, MemoryAppPreferences()) { true },
        ).apply {
            coreAccounts =
                listOf(
                    AccountSummary(
                        id = "a",
                        email = "user1@example.com",
                        imapHost = "127.0.0.1",
                        imapPort = 1143,
                        smtpHost = "127.0.0.1",
                        smtpPort = 1025,
                        tls = false,
                        starttls = true,
                        smtpTls = false,
                        smtpStarttls = true,
                    ),
                )
            selectedCoreAccountId = "a"
            selectedCoreFolder = "INBOX"
            initialThreadsLoaded = true
        }

    private class RecordingCore : MeronCore {
        // Appended to off the test's thread while the test reads it: each call
        // swaps in a new list, so a reader never iterates one being changed.
        @Volatile
        var threadLists: List<JsonObject> = emptyList()
            private set

        override suspend fun invoke(
            command: String,
            payloadJson: String,
        ): String =
            when (command) {
                MobileCommand.FolderList -> {
                    """{"folders":[{"account_id":"a","name":"INBOX","role":"inbox"}]}"""
                }

                MobileCommand.ThreadList -> {
                    threadLists += Json.parseToJsonElement(payloadJson).jsonObject
                    """{"threads":[{"id":"a#INBOX#t${threadLists.size}","account_id":"a","folder_id":"INBOX",""" +
                        """"subject":"hello","date":${threadLists.size}}],"next_cursor":"cursor-1"}"""
                }

                else -> {
                    "{}"
                }
            }

        override fun events(): CoreEventStream =
            object : CoreEventStream {
                override fun subscribe(listener: (CoreEvent) -> Unit): CloseableHandle = CloseableHandle {}
            }

        override suspend fun protocolVersion(): Int = 0
    }

    private class NoopPlatformServices : PlatformServices {
        override fun openUrl(url: String) {}

        override fun openOAuthUrl(
            url: String,
            callbackScheme: String,
            onCallback: (String) -> Unit,
            onFailure: (String) -> Unit,
        ) {}

        override fun copyText(
            label: String,
            value: String,
        ) {}

        override fun copyImage(
            bytes: ByteArray,
            mimeType: String,
            label: String,
        ) {}

        override fun shareFile(
            bytes: ByteArray,
            fileName: String,
            mimeType: String,
        ) {}

        override fun saveFile(
            bytes: ByteArray,
            fileName: String,
            mimeType: String,
        ) {}

        override fun pickFile(
            mimeTypes: List<String>,
            onPicked: (PickedFile?) -> Unit,
        ) {}

        override fun pickImage(onPicked: (PickedFile?) -> Unit) {}
    }

    private class NoopLocaleController : LocaleController {
        override fun systemLanguageTag(): String = ""

        override fun applySystem(tag: String) {}

        override fun deviceLanguageTag(): String = "en-US"

        override fun displayName(tag: String): String = tag
    }
}
