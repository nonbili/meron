package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.CloseableHandle
import jp.nonbili.meron.shared.CoreEvent
import jp.nonbili.meron.shared.CoreEventStream
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.MeronCore
import kotlinx.coroutines.CoroutineScope
import kotlin.coroutines.EmptyCoroutineContext
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class StartupTargetTest {
    private val prefs = MemoryAppPreferences()
    private val kanbanPrefs = MemoryAppPreferences()

    private fun openedLast(
        screen: Screen,
        accountId: String,
        folder: String,
    ) {
        saveLastTopScreen(prefs, screen)
        saveLastMailLocation(prefs, accountId, folder)
    }

    @Test
    fun opensTheLastUsedScreenByDefault() {
        openedLast(Screen.Calendar, "acct-1", "Archive")

        val state = testState()

        assertNull(state.startupTarget)
        assertEquals(Screen.Calendar, state.screen)
        assertEquals("acct-1", state.selectedCoreAccountId)
        assertEquals("Archive", state.selectedCoreFolder)
    }

    @Test
    fun opensTheChosenMailboxWhateverWasUsedLast() {
        openedLast(Screen.Calendar, "acct-1", "Archive")
        listOf(
            StartupTarget(UNIFIED_ACCOUNT_ID),
            StartupTarget("acct-2", "Projects/Work"),
            StartupTarget(viewAccountId("receipts")),
        ).forEach { target ->
            saveStartupTarget(prefs, target)

            val state = testState()

            assertEquals(Screen.Mail, state.screen)
            assertEquals(target.accountId, state.selectedCoreAccountId)
            assertEquals(target.folderId, state.selectedCoreFolder)
        }
    }

    @Test
    fun opensTheChosenBoard() {
        saveKanbanBoards(kanbanPrefs, listOf(board("b1"), board("b2")))
        saveActiveKanbanBoardId(kanbanPrefs, "b1")
        saveStartupTarget(prefs, StartupTarget(boardId = "b2"))

        val state = testState()

        assertEquals(Screen.Kanban, state.screen)
        assertEquals("b2", state.activeKanbanBoardId)
    }

    @Test
    fun aDeletedBoardGivesWayToTheLastUsedScreen() {
        openedLast(Screen.Mail, "acct-1", "Archive")
        saveKanbanBoards(kanbanPrefs, listOf(board("b1")))
        saveActiveKanbanBoardId(kanbanPrefs, "b1")
        saveStartupTarget(prefs, StartupTarget(boardId = "gone"))

        val state = testState()

        assertEquals(Screen.Mail, state.screen)
        assertEquals("acct-1", state.selectedCoreAccountId)
        assertEquals("b1", state.activeKanbanBoardId)
    }

    @Test
    fun aRemovedAccountGivesWayToTheLastUsedScreen() {
        openedLast(Screen.Calendar, "acct-1", "Archive")
        saveStartupTarget(prefs, StartupTarget("gone", "Sent"))
        val state = testState()

        state.applyAccounts("""{"accounts":[{"id":"acct-1","email":"one@example.com"}]}""")

        assertEquals(Screen.Calendar, state.screen)
        assertEquals("acct-1", state.selectedCoreAccountId)
        assertEquals("Archive", state.selectedCoreFolder)
    }

    @Test
    fun aRemovedAccountDoesNotTakeTheUserOffAScreenOpenedSince() {
        openedLast(Screen.Calendar, "acct-1", "Archive")
        saveStartupTarget(prefs, StartupTarget("gone", "Sent"))
        val state = testState()

        state.screen = Screen.Settings
        state.applyAccounts("""{"accounts":[{"id":"acct-1","email":"one@example.com"}]}""")

        assertEquals(Screen.Settings, state.screen)
    }

    @Test
    fun theStartScreenBecomesTheLastUsedOne() {
        openedLast(Screen.Calendar, "acct-1", "Archive")
        saveKanbanBoards(kanbanPrefs, listOf(board("b1"), board("b2")))
        saveActiveKanbanBoardId(kanbanPrefs, "b1")
        saveStartupTarget(prefs, StartupTarget(boardId = "b2"))
        val state = testState()

        state.applyAccounts("""{"accounts":[{"id":"acct-1","email":"one@example.com"}]}""")
        state.chooseStartupTarget(null)

        val next = testState()
        assertEquals(Screen.Kanban, next.screen)
        assertEquals("b2", next.activeKanbanBoardId)
    }

    @Test
    fun deletingTheFolderClearsTheChoice() {
        saveStartupTarget(prefs, StartupTarget("acct-1", "Work/Reports"))
        val state = testState()

        state.clearDeletedStartupFolder("acct-2", setOf("Work/Reports"))
        assertEquals("Work/Reports", loadStartupTarget(prefs)?.folderId)

        state.clearDeletedStartupFolder("acct-1", setOf("Work", "Work/Reports"))
        assertNull(state.startupTarget)
        assertNull(loadStartupTarget(prefs))
    }

    @Test
    fun aFolderMissingFromTheListingClearsTheChoice() {
        val target = StartupTarget("acct-1", "Work")
        saveStartupTarget(prefs, target)
        val state = testState()

        fun listed(vararg names: String) = state.clearMissingStartupFolder("acct-1", names.map { FolderSummary("acct-1", it) })

        listed("INBOX")
        listed("INBOX", "Work")
        assertEquals(target, loadStartupTarget(prefs))

        // Only the inbox answers to any casing.
        listed("INBOX", "work")
        assertNull(loadStartupTarget(prefs))
    }

    @Test
    fun followsAFolderRename() {
        saveStartupTarget(prefs, StartupTarget("acct-1", "Work"))
        val state = testState()

        state.renameStartupFolder("acct-2", mapOf("Work" to "Other"))
        assertEquals("Work", loadStartupTarget(prefs)?.folderId)

        state.renameStartupFolder("acct-1", mapOf("Work" to "Jobs"))
        assertEquals(StartupTarget("acct-1", "Jobs"), state.startupTarget)
        assertEquals(StartupTarget("acct-1", "Jobs"), loadStartupTarget(prefs))
    }

    @Test
    fun choosingLastUsedClearsTheChoice() {
        val state = testState()
        state.chooseStartupTarget(StartupTarget(UNIFIED_ACCOUNT_ID))
        assertEquals(StartupTarget(UNIFIED_ACCOUNT_ID), loadStartupTarget(prefs))

        state.chooseStartupTarget(null)
        assertNull(loadStartupTarget(prefs))
    }

    @Test
    fun anUnreadableChoiceIsTheDefault() {
        prefs.putString(STARTUP_TARGET_PREF, "not json")
        assertNull(loadStartupTarget(prefs))
        prefs.putString(STARTUP_TARGET_PREF, "{}")
        assertNull(loadStartupTarget(prefs))
    }

    private fun board(id: String) = KanbanBoardSpec(id = id, name = id, columns = emptyList())

    private fun testState(core: MeronCore = FakeCore()) =
        MeronMobileState(
            scope = CoroutineScope(EmptyCoroutineContext),
            core = core,
            coreLoaded = true,
            prefs = prefs,
            kanbanPrefs = kanbanPrefs,
            services = FakePlatformServices(),
            locale = FakeLocaleController(),
            mobileHost = DefaultMobileHost(),
            settingsMirror = SettingsMirror(core, prefs) { true },
        )

    private class FakePlatformServices : PlatformServices {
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

    private class FakeLocaleController : LocaleController {
        override fun systemLanguageTag(): String = ""

        override fun applySystem(tag: String) {}

        override fun deviceLanguageTag(): String = "en-US"

        override fun displayName(tag: String): String = tag
    }

    private class FakeCore : MeronCore {
        override suspend fun invoke(
            command: String,
            payloadJson: String,
        ): String = "{}"

        override fun events(): CoreEventStream =
            object : CoreEventStream {
                override fun subscribe(listener: (CoreEvent) -> Unit): CloseableHandle = CloseableHandle {}
            }

        override suspend fun protocolVersion(): Int = 0
    }
}
